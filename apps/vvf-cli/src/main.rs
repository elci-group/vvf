// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Local-only experimental reference frontend.
#![forbid(unsafe_code)]
use std::{env, fs, io::Write, path::Path, process::ExitCode, time::Instant};
use vvf_compiler::experts::{
    select_encoding_over_scenes, select_encoding_with_experts, ExpertProfile, ENTROPY_CODED,
    EXPERT_REGISTRY, HYBRID_DOT_LINE, HYBRID_SCOPED_DOTS, PROPERTY_VIDEO, TEMPORAL_BREAKS,
};
use vvf_compiler::{
    compile_scene, compile_scene_alternatives, CompileOptions, SceneCompileOptions,
};
use vvf_container::cidm::parse_cidm;
use vvf_container::coded::{coded_mode, decode_samples_range, key_frames, rekey, KeyPolicy};
use vvf_container::hdls::{is_scoped, parse_hybrid, parse_scoped};
use vvf_container::hdls_archive::{open_hybrid_archive, DEFAULT_TILE_PIXELS};
use vvf_container::property_video::parse_property_video;
use vvf_container::temporal::{inspect_temporal_scene, parse_temporal_scene};
use vvf_container::zoned::{parse_zone_tree, ZONED_VERSION};
use vvf_container::{encode_scene, encode_zonal_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, GateKind, Limits, Programme, Scene};
use vvf_decoder::cidm::CidmDecoder;
use vvf_decoder::hdls::HybridDecoder;
use vvf_decoder::hdls_paged::PagedHybridDecoder;
use vvf_decoder::hdls_scoped::ScopedDecoder;
use vvf_decoder::property_video::PropertyDecoder;
use vvf_decoder::temporal::TemporalDecoder;
use vvf_decoder::zonal_cache::ZonalDecoder;
use vvf_decoder::Decoder;
use vvf_verify::sha256::{hex, Sha256};

#[path = "audio.rs"]
mod audio;

// Explicit paths also resolve when tools/td003-heap compiles this as a module.
#[path = "hdls_source.rs"]
mod hdls_source;
#[path = "play.rs"]
mod play;
#[path = "shadow.rs"]
mod shadow;
#[path = "spill.rs"]
mod spill;
#[path = "spatial.rs"]
mod spatial;
#[path = "tiled.rs"]
mod tiled;
#[path = "transcode.rs"]
mod transcode;
use vvf_verify::{
    quality, source_encode, source_read, synthetic, window_frames, QualityAccumulator, SourceStream,
};

/// The standard decoder. `VVF_NO_GATE_CURSOR` disables the sequential gate
/// cursor (VVF-SSA-001 Phase 1) for ablation. `VVF_NO_BLOCK_HEADERS` disables
/// row block headers. Output is identical either way.
fn standard_decoder(scene: vvf_core::Scene, limits: Limits) -> Result<Decoder, Error> {
    Ok(Decoder::new_scene(scene, limits)?
        .with_gate_cursor(env::var_os("VVF_NO_GATE_CURSOR").is_none())
        .with_block_headers(env::var_os("VVF_NO_BLOCK_HEADERS").is_none()))
}

fn phase_time(name: &str, started: Instant) {
    if env::var_os("VVF_PHASE_TIMING").is_some() {
        eprintln!(
            "phase={} seconds={:.9}",
            name,
            started.elapsed().as_secs_f64()
        );
    }
}

fn read(path: &str, limits: &Limits) -> Result<Vec<u8>, Error> {
    #[cfg(feature = "mesut")]
    return vvf_execution::pool()?.read_file(Path::new(path), limits.max_file_bytes);
    #[cfg(not(feature = "mesut"))]
    read_serial(path, limits)
}
#[cfg(not(feature = "mesut"))]
fn read_serial(path: &str, limits: &Limits) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = file.read(&mut chunk).map_err(io_error)?;
        if read == 0 {
            break;
        }
        if bytes
            .len()
            .checked_add(read)
            .ok_or(Error::Limit("input bytes"))?
            > limits.max_file_bytes
        {
            return Err(Error::Limit("input bytes"));
        }
        let required = bytes.len() + read;
        if required > bytes.capacity() {
            let capacity = bytes
                .capacity()
                .saturating_mul(2)
                .max(8192)
                .max(required)
                .min(limits.max_file_bytes);
            bytes
                .try_reserve_exact(capacity - bytes.len())
                .map_err(|_| Error::Limit("input allocation"))?;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok(bytes)
}
/// Stream an RGBV source: only one raw frame is buffered while parsing, so
/// the serialized file and the parsed video are never resident together.
/// Oversized files are refused before reading, as `read` refuses them.
fn read_source(path: &str, limits: &Limits) -> Result<vvf_core::Video, Error> {
    let file = fs::File::open(path).map_err(io_error)?;
    let length = file.metadata().map_err(io_error)?.len();
    if usize::try_from(length).map_or(true, |length| length > limits.max_file_bytes) {
        return Err(Error::Limit("input bytes"));
    }
    source_read(&mut std::io::BufReader::new(file), limits)
}
fn io_error(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

/// An RGBV source named on the command line: a file, or `-` for stdin.
#[derive(Clone, Copy)]
enum SourceInput<'a> {
    File(&'a str),
    Stdin,
}

impl<'a> SourceInput<'a> {
    fn new(argument: &'a str) -> Self {
        if argument == "-" {
            Self::Stdin
        } else {
            Self::File(argument)
        }
    }

    /// Opens the source as a frame stream. A file may be opened again to
    /// re-read it; stdin can be read once.
    fn open(self, limits: &Limits) -> Result<SourceStream<Box<dyn std::io::Read>>, Error> {
        let reader: Box<dyn std::io::Read> = match self {
            Self::File(path) => Box::new(std::io::BufReader::with_capacity(
                1 << 20,
                fs::File::open(path).map_err(io_error)?,
            )),
            Self::Stdin => Box::new(std::io::BufReader::with_capacity(1 << 20, std::io::stdin())),
        };
        SourceStream::open(reader, limits)
    }
}

/// Whether a command-line input is an RGBV source rather than a container:
/// stdin (`-`), or a file that starts with the RGBV magic.
fn is_source(argument: &str) -> Result<bool, Error> {
    if argument == "-" {
        return Ok(true);
    }
    let mut magic = [0u8; 4];
    let mut file = fs::File::open(argument).map_err(io_error)?;
    let mut got = 0;
    while got < magic.len() {
        match std::io::Read::read(&mut file, &mut magic[got..]).map_err(io_error)? {
            0 => break,
            read => got += read,
        }
    }
    Ok(&magic[..got] == b"RGBV")
}

/// Streams an RGBV source once and reports its header and digest.
fn report_source(input: SourceInput<'_>, limits: &Limits) -> Result<(), Error> {
    let mut stream = input.open(limits)?;
    let info = stream.info();
    let mut frame = Vec::new();
    let mut repeated = 0u32;
    let mut previous = Vec::new();
    while stream.read_frame(&mut frame)? {
        repeated += u32::from(frame == previous);
        std::mem::swap(&mut frame, &mut previous);
    }
    let digest = stream.finish()?;
    println!(
        "source=rgbv width={} height={} timebase={}/{} frames={} repeated_frames={} bytes={} sha256={}",
        info.width,
        info.height,
        info.timebase_num,
        info.timebase_den,
        info.frame_count,
        repeated,
        info.file_bytes().unwrap_or(0),
        hex(&digest)
    );
    Ok(())
}

/// Decodes every frame in windows of `VERIFY_WINDOW_BYTES`, releasing each
/// window before the next, and returns the frame count.
fn decode_in_windows(
    count: u32,
    mut decode: impl FnMut(u32, u32) -> Result<vvf_core::Video, Error>,
) -> Result<u32, Error> {
    if count == 0 {
        return Err(Error::Invalid("verification frame count"));
    }
    let first = decode(0, 1)?;
    let window = window_frames(
        first.width as usize * first.height as usize,
        VERIFY_WINDOW_BYTES,
    );
    drop(first);
    let mut start = 1;
    while start < count {
        let end = start.saturating_add(window).min(count);
        decode(start, end)?;
        start = end;
    }
    Ok(count)
}

/// Decoded RGB per verification window (VVF-TD-003 §11).
const VERIFY_WINDOW_BYTES: usize = 32 << 20;

/// Capacity of the buffered reader in front of a source stream.
const STREAM_BUFFER_BYTES: usize = 1 << 20;

/// The encoder memory budget when none is declared.
pub(crate) const DEFAULT_MEMORY_BUDGET: usize = 1 << 30;
/// The smallest encoder memory budget `--memory-budget` accepts.
pub(crate) const MIN_MEMORY_BUDGET: usize = 512 << 20;
/// The largest encoder memory budget `--memory-budget` accepts.
pub(crate) const MAX_MEMORY_BUDGET: usize = 8 << 30;

/// Lifts the `MIN_MEMORY_BUDGET`..=`MAX_MEMORY_BUDGET` range of
/// `--memory-budget` when set to `1`, for tests and research runs that
/// exercise bounded behaviour on small clips. Not a user option.
const ANY_MEMORY_BUDGET_ENV: &str = "VVF_ALLOW_ANY_MEMORY_BUDGET";

/// Memory profiles (VVF-TD-003 §12): engineering targets for the encoder's
/// declared budget, independent of the expert profiles. All lie within the
/// accepted budget range.
const MEMORY_PROFILES: [(&str, usize); 4] = [
    ("consumer", 512 << 20),
    ("balanced", 1 << 30),
    ("performance", 2 << 30),
    ("workstation", 4 << 30),
];

/// How the encoder's memory budget is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryBudgetSetting {
    /// A fixed ceiling in bytes: declared, a profile's, or the default.
    Fixed(usize),
    /// `--memory-budget dynamic`: the ceiling follows the memory the system
    /// has available, between `MIN_MEMORY_BUDGET` and `MAX_MEMORY_BUDGET`,
    /// throughout the encode.
    Dynamic,
}

impl MemoryBudgetSetting {
    /// The budget plans are chosen from. A dynamic budget plans for its
    /// floor, so the plan holds at any ceiling the encode may reach and does
    /// not depend on the machine's state.
    fn planning_bytes(self) -> usize {
        match self {
            Self::Fixed(bytes) => bytes,
            Self::Dynamic => MIN_MEMORY_BUDGET,
        }
    }
}

/// The encoder memory budget set by `--memory-budget N[KiB|MiB|GiB]`,
/// `--memory-budget dynamic` or `--memory-profile NAME`; without either it
/// is `DEFAULT_MEMORY_BUDGET`. A size must lie between `MIN_MEMORY_BUDGET`
/// and `MAX_MEMORY_BUDGET`.
pub(crate) fn memory_budget_setting(args: &[String]) -> Result<MemoryBudgetSetting, Error> {
    let value = |flag: &str| {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
    };
    match (value("--memory-budget"), value("--memory-profile")) {
        (Some(_), Some(_)) => Err(Error::Invalid(
            "select --memory-budget or --memory-profile, not both",
        )),
        (Some("dynamic"), None) => Ok(MemoryBudgetSetting::Dynamic),
        (Some(text), None) => {
            let (digits, unit) = match text.find(|c: char| !c.is_ascii_digit()) {
                Some(split) => text.split_at(split),
                None => (text, ""),
            };
            let scale: usize = match unit {
                "" | "B" => 1,
                "KiB" => 1 << 10,
                "MiB" => 1 << 20,
                "GiB" => 1 << 30,
                _ => {
                    return Err(Error::Invalid(
                        "--memory-budget must be N[KiB|MiB|GiB] or dynamic",
                    ))
                }
            };
            let bytes = digits
                .parse::<usize>()
                .ok()
                .and_then(|count| count.checked_mul(scale))
                .filter(|&bytes| bytes > 0)
                .ok_or(Error::Invalid("--memory-budget must be a positive size"))?;
            let unchecked = std::env::var(ANY_MEMORY_BUDGET_ENV).is_ok_and(|v| v == "1");
            if !unchecked && !(MIN_MEMORY_BUDGET..=MAX_MEMORY_BUDGET).contains(&bytes) {
                return Err(Error::Invalid(
                    "--memory-budget must be between 512MiB and 8GiB",
                ));
            }
            Ok(MemoryBudgetSetting::Fixed(bytes))
        }
        (None, Some(name)) => MEMORY_PROFILES
            .iter()
            .find(|(profile, _)| *profile == name)
            .map(|&(_, bytes)| MemoryBudgetSetting::Fixed(bytes))
            .ok_or(Error::Invalid(
                "--memory-profile must be consumer, balanced, performance or workstation",
            )),
        (None, None) => Ok(MemoryBudgetSetting::Fixed(DEFAULT_MEMORY_BUDGET)),
    }
}

/// Memory the system can give this process now: `MemAvailable`, capped by
/// the cgroup's remaining allowance when one is set. `None` when neither
/// can be read (not Linux).
fn available_system_memory() -> Option<usize> {
    let meminfo = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("MemAvailable:"))
                .and_then(|rest| rest.trim().strip_suffix("kB"))
                .and_then(|kib| kib.trim().parse::<usize>().ok())
                .map(|kib| kib.saturating_mul(1 << 10))
        });
    let read = |name: &str| {
        std::fs::read_to_string(format!("/sys/fs/cgroup/{name}"))
            .ok()
            .and_then(|text| text.trim().parse::<usize>().ok())
    };
    // cgroup v2; `memory.max` reads `max` when unlimited, which parses as None.
    let cgroup = read("memory.max")
        .zip(read("memory.current"))
        .map(|(max, current)| max.saturating_sub(current));
    match (meminfo, cgroup) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The ceiling a dynamic budget takes when `reserved` bytes are held and
/// the system has `free` bytes available: what is held plus half of what is
/// free, the other half left for the system and for memory outside the
/// ledger, within the accepted range.
fn dynamic_limit(reserved: usize, free: usize) -> usize {
    reserved
        .saturating_add(free / 2)
        .clamp(MIN_MEMORY_BUDGET, MAX_MEMORY_BUDGET)
}

/// How often a dynamic budget samples the system's available memory.
const DYNAMIC_SAMPLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// The thread moving a dynamic budget's ceiling, and the lowest and highest
/// ceilings it applied. Dropping it stops the thread.
struct DynamicBudget {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    range: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DynamicBudget {
    /// Sets `budget`'s ceiling from the system's available memory now, and
    /// keeps moving it with that memory until dropped. Without a reading the
    /// ceiling stays at `DEFAULT_MEMORY_BUDGET`.
    fn start(budget: vvf_execution::MemoryBudget) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        let apply = |budget: &vvf_execution::MemoryBudget| {
            let target = available_system_memory().map_or(DEFAULT_MEMORY_BUDGET, |free| {
                dynamic_limit(budget.usage().0, free)
            });
            budget.set_limit(target)
        };
        let first = apply(&budget);
        let range = Arc::new(Mutex::new((first, first)));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (range, stop) = (Arc::clone(&range), Arc::clone(&stop));
            std::thread::Builder::new()
                .name("vvf-memory-budget".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::park_timeout(DYNAMIC_SAMPLE_INTERVAL);
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let limit = apply(&budget);
                        let mut range = range.lock().unwrap_or_else(|e| e.into_inner());
                        *range = (range.0.min(limit), range.1.max(limit));
                    }
                })
                .ok()
        };
        Self {
            stop,
            range,
            thread,
        }
    }

    fn range(&self) -> (usize, usize) {
        *self.range.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for DynamicBudget {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// One memory ledger across an encode (VVF-TD-003 Phase 2, §6), on the
/// `vvf-execution` governor.
///
/// Whatever stays resident between stages (source frames, compiled scenes,
/// encoded bytes, verification buffers, the decoder's parse) holds a
/// reservation sized from its actual capacity, and each stage runs with
/// `max_output_bytes` lowered to the ledger's remaining headroom. Stages
/// already bound their own working sets by that cap, so the encode as a whole
/// stays within the budget. Without a declared budget the ledger is
/// unbounded and every stage sees exactly the caller's limits.
struct Ledger {
    budget: vvf_execution::MemoryBudget,
    declared: Option<usize>,
    limits: Limits,
    /// Whether stage boundaries are reported (not for child ledgers).
    observed: bool,
    /// What moves the ceiling of a dynamic budget.
    dynamic: Option<DynamicBudget>,
}

impl Ledger {
    fn new(declared: Option<usize>, limits: Limits) -> Self {
        Self {
            budget: vvf_execution::MemoryBudget::new(declared.unwrap_or(usize::MAX)),
            declared,
            limits,
            observed: true,
            dynamic: None,
        }
    }

    /// The ledger of an encode under `setting`. A dynamic ledger plans for
    /// the budget's floor while its ceiling follows available memory.
    fn for_setting(setting: MemoryBudgetSetting, limits: Limits) -> Self {
        let mut ledger = Self::new(Some(setting.planning_bytes()), limits);
        if setting == MemoryBudgetSetting::Dynamic {
            ledger.dynamic = Some(DynamicBudget::start(ledger.budget.clone()));
        }
        ledger
    }

    /// A ledger of its own `bytes` for work that runs beside this ledger's
    /// stages (pass 1 of the next span while pass 2 consolidates this one),
    /// with those bytes held here. Unbounded when this ledger is. It never
    /// reports stage boundaries: the bytes it holds are already counted here.
    fn child(&self, bytes: usize, what: &'static str) -> Result<(Ledger, Held), Error> {
        let bounded = self.declared.is_some();
        let held = self.reserve(if bounded { bytes } else { 0 }, what)?;
        let ledger = Ledger {
            budget: vvf_execution::MemoryBudget::new(if bounded { bytes } else { usize::MAX }),
            declared: self.declared.map(|_| bytes),
            limits: self.limits,
            observed: false,
            dynamic: None,
        };
        Ok((ledger, held))
    }

    fn reserve(&self, bytes: usize, what: &'static str) -> Result<Held, Error> {
        let reservation = self.budget.reserve(bytes).map_err(|_| Error::Limit(what))?;
        Ok(Held(reservation))
    }

    fn available(&self) -> usize {
        self.budget.available()
    }

    /// Limits for the next stage: its allocation cap is the caller's, or what
    /// the ledger has left if that is less.
    fn stage(&self) -> Limits {
        Limits {
            max_output_bytes: self.limits.max_output_bytes.min(self.available()),
            ..self.limits
        }
    }

    fn peak(&self) -> usize {
        self.budget.usage().1
    }

    /// Marks the start of a stage for an observer.
    fn boundary(&self, stage: &'static str) {
        if !self.observed {
            return;
        }
        if let Some(observer) = STAGE_OBSERVER.get() {
            observer(stage, self.budget.usage().0);
        }
    }

    /// The declared budget, if any.
    fn declared(&self) -> Option<usize> {
        self.declared
    }

    /// The caller's limits, before any ledger narrowing.
    fn limits(&self) -> Limits {
        self.limits
    }

    fn budget_label(&self) -> String {
        if let Some(dynamic) = &self.dynamic {
            let (low, high) = dynamic.range();
            return format!("dynamic memory_limit_low={low} memory_limit_high={high}");
        }
        self.declared
            .map_or_else(|| "unbounded".to_string(), |bytes| bytes.to_string())
    }
}

/// Observer of encode stage boundaries: the stage about to start and the
/// ledger's reserved bytes. Only `tools/td003-heap` sets it, to compare live
/// heap with the ledger (invariant I2); `vvf` never does.
pub(crate) static STAGE_OBSERVER: std::sync::OnceLock<fn(&'static str, usize)> =
    std::sync::OnceLock::new();

/// A ledger reservation; dropping it releases the bytes.
struct Held(vvf_execution::Reservation);

impl Held {
    /// Grows the reservation before the memory is allocated.
    fn grow(&mut self, bytes: usize, what: &'static str) -> Result<(), Error> {
        self.0.resize(bytes).map_err(|_| Error::Limit(what))
    }

    /// Shrinks the reservation after memory has been freed.
    fn set(&mut self, bytes: usize) {
        // Shrinking never exceeds the budget, so it cannot fail.
        let bytes = bytes.min(self.0.bytes());
        let _ = self.0.resize(bytes);
    }
}

/// What decoded frames are checked against.
enum Reference<'a> {
    /// The source read frame by frame. When re-read, its digest must match
    /// the digest of the first read.
    Stream(SourceStream<Box<dyn std::io::Read>>, Option<[u8; 32]>),
    /// The source still resident (lossy encodes of a source read from stdin).
    Resident(&'a vvf_core::Video),
    /// Only the source digest (lossless encodes of a source read from stdin):
    /// exact reconstruction reproduces the source bytes, hence the digest.
    Digest([u8; 32]),
}

struct Verification {
    /// `None` when only digests were compared.
    quality: Option<vvf_verify::Quality>,
    decoded_digest: [u8; 32],
    /// The digest of a streamed source.
    source_digest: Option<[u8; 32]>,
    windows: u32,
    window_frames: u32,
}

/// A decoder of tick ranges: whole-buffer playback, or a file-backed tiled
/// decoder.
trait Sequence {
    fn frame_count(&self) -> u32;
    fn decode_sequence(&mut self, start: u32, end: u32) -> Result<vvf_core::Video, Error>;
}

impl Sequence for Playback {
    fn frame_count(&self) -> u32 {
        Playback::frame_count(self)
    }

    fn decode_sequence(&mut self, start: u32, end: u32) -> Result<vvf_core::Video, Error> {
        Playback::decode_sequence(self, start, end)
    }
}

/// Decodes `playback` in windows of whole frames and compares each window
/// with `reference` before decoding the next, so neither sequence is ever
/// wholly resident. The decoded digest covers the RGBV serialization that
/// `vvf decode` would write.
fn verify_windowed(
    playback: &mut dyn Sequence,
    reference: Reference<'_>,
    window_bytes: usize,
) -> Result<Verification, Error> {
    let count = playback.frame_count();
    if count == 0 {
        return Err(Error::Invalid("verification frame count"));
    }
    let first = playback.decode_sequence(0, 1)?;
    let (width, height) = (first.width, first.height);
    let pixels = (first.width as usize)
        .checked_mul(first.height as usize)
        .ok_or(Error::Limit("pixels"))?;
    let window = window_frames(pixels, window_bytes);
    let mut decoded_hash = Sha256::default();
    decoded_hash.update(b"RGBV");
    for n in [
        first.width,
        first.height,
        first.timebase_num,
        first.timebase_den,
        count,
    ] {
        decoded_hash.update(&n.to_le_bytes());
    }
    drop(first);
    let mut accumulator = QualityAccumulator::default();
    let mut source_frame = Vec::new();
    let mut reference = reference;
    match &reference {
        Reference::Stream(stream, _) => {
            let info = stream.info();
            if (info.width, info.height, info.frame_count) != (width, height, count) {
                return Err(Error::Invalid("source and container geometry differ"));
            }
        }
        Reference::Resident(video) => {
            if (video.width, video.height, video.frames.len()) != (width, height, count as usize) {
                return Err(Error::Invalid("source and container geometry differ"));
            }
        }
        Reference::Digest(_) => {}
    }
    // One frame of RGB24 bytes, so the digest is fed in large blocks.
    let mut frame_bytes = Vec::new();
    frame_bytes
        .try_reserve_exact(pixels.checked_mul(3).ok_or(Error::Limit("pixels"))?)
        .map_err(|_| Error::Limit("verification allocation"))?;
    let mut windows = 0;
    let mut start = 0;
    while start < count {
        let end = start.saturating_add(window).min(count);
        let decoded = playback.decode_sequence(start, end)?;
        for (offset, frame) in decoded.frames.iter().enumerate() {
            if frame.len() != pixels {
                return Err(Error::Invalid("decoded frame dimensions"));
            }
            frame_bytes.clear();
            frame_bytes.extend(frame.iter().flatten());
            decoded_hash.update(&frame_bytes);
            match &mut reference {
                Reference::Stream(stream, _) => {
                    if !stream.read_frame(&mut source_frame)? {
                        return Err(Error::Invalid("source length"));
                    }
                    accumulator.push(&source_frame, frame)?;
                }
                Reference::Resident(video) => {
                    accumulator.push(&video.frames[start as usize + offset], frame)?;
                }
                Reference::Digest(_) => {}
            }
        }
        windows += 1;
        start = end;
    }
    let decoded_digest = decoded_hash.finish();
    let mut source_digest = None;
    let quality = match reference {
        Reference::Stream(stream, expected) => {
            let digest = stream.finish()?;
            if expected.is_some_and(|expected| expected != digest) {
                return Err(Error::Invalid("source changed during encoding"));
            }
            source_digest = Some(digest);
            Some(accumulator.finish()?)
        }
        Reference::Resident(_) => Some(accumulator.finish()?),
        Reference::Digest(expected) => {
            if decoded_digest != expected {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            None
        }
    };
    Ok(Verification {
        quality,
        decoded_digest,
        source_digest,
        windows,
        window_frames: window,
    })
}
/// `--start` and `--end` (exclusive) frame indexes, as given.
fn frame_range(args: &[String]) -> Result<(Option<u32>, Option<u32>), Error> {
    let value = |flag: &str| -> Result<Option<u32>, Error> {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| {
                pair[1]
                    .parse::<u32>()
                    .map_err(|_| Error::Invalid("--start and --end must be frame indexes"))
            })
            .transpose()
    };
    Ok((value("--start")?, value("--end")?))
}

/// The requested frames, defaulting to the whole file.
fn resolve_range(requested: (Option<u32>, Option<u32>), count: u32) -> Result<(u32, u32), Error> {
    let (start, end) = (requested.0.unwrap_or(0), requested.1.unwrap_or(count));
    if start >= end || end > count {
        return Err(Error::Invalid("frame range"));
    }
    Ok((start, end))
}

/// Keep work telemetry separate from binary RGBV output.
fn report_decode_n(control: Option<&vvf_container::coded::decode_n::DecodeN>) {
    if let Some(control) = control {
        let (decoded, held) = control.work();
        let fidelity = if control.get() == 0 {
            "encoded-exact"
        } else {
            "experimental"
        };
        eprintln!("decode_n={} policy=suffix-hold-v1 decoded_tile_frames={decoded} held_tile_frames={held} fidelity={fidelity}", control.get());
    }
}

fn decode_n_option(
    args: &[String],
) -> Result<Option<vvf_container::coded::decode_n::DecodeN>, Error> {
    option(args, "--decode-n")
        .map(|value| {
            let n = value
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= 64)
                .ok_or(Error::Invalid("--decode-n must be 0..64"))?;
            vvf_container::coded::decode_n::DecodeN::new(n)
        })
        .transpose()
}

/// Decode a samples file to RGBV from the nearest independent key.
fn decode_coded_samples(
    bytes: &[u8],
    requested: (Option<u32>, Option<u32>),
    path: &str,
    control: Option<&vvf_container::coded::decode_n::DecodeN>,
    limits: &Limits,
) -> Result<(), Error> {
    let header =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (width, height, num, den, count) =
        (header(8), header(12), header(16), header(20), header(24));
    let (start, end) = resolve_range(requested, count)?;
    let frames = end - start;
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(frames as usize))
        .and_then(|n| n.checked_mul(3))
        .and_then(|n| n.checked_add(24))
        .ok_or(Error::Limit("source bytes"))?;
    if size > limits.max_file_bytes {
        return Err(Error::Limit("source bytes"));
    }
    let mut writer = std::io::BufWriter::new(decode_output(path)?);
    writer.write_all(b"RGBV").map_err(io_error)?;
    for n in [width, height, num, den, frames] {
        writer.write_all(&n.to_le_bytes()).map_err(io_error)?;
    }
    let mut raw = Vec::new();
    let started = Instant::now();
    let mut emit = |_, frame: &[vvf_core::Rgb]| {
        raw.clear();
        raw.extend(frame.iter().flatten());
        writer.write_all(&raw).map_err(io_error)?;
        // Stdout is the transcoder pipe. Flushing each frame lets a full
        // pipe stop the decoder before it reconstructs the next one.
        if path == "-" {
            writer.flush().map_err(io_error)?;
        }
        Ok(())
    };
    let stats = match control {
        Some(control) => vvf_container::coded::decode_n::decode_samples_range_with_n(
            bytes, start, end, limits, control, &mut emit,
        ),
        None => decode_samples_range(bytes, start, end, limits, &mut emit),
    }?;
    writer.flush().map_err(io_error)?;
    report_decode_n(control);
    if requested != (None, None) {
        let report = format!(
            "range={start}..{end} key={} decoded_frames={} decoded_payload_bytes={} decode_ms={}",
            stats.key,
            stats.decoded_frames,
            stats.decoded_bytes,
            started.elapsed().as_millis()
        );
        // With `-o -` stdout carries the frames.
        if path == "-" {
            eprintln!("{report}");
        } else {
            println!("{report}");
        }
    }
    Ok(())
}

/// Stream a standard scene to stdout one frame at a time.
///
/// `decode_sequence` keeps every frame, then writes them. A pipe consumer
/// can block this writer after a single frame, which it cannot do once the
/// whole interval is already resident.
fn stream_stdout(decoder: &Decoder, start: u32, end: u32) -> Result<(), Error> {
    let (width, height, num, den) = {
        let programme = decoder.programme();
        (
            programme.width,
            programme.height,
            programme.timebase_num,
            programme.timebase_den,
        )
    };
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("decode output size"))?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(
        pixels
            .checked_mul(3)
            .ok_or(Error::Limit("decode output size"))?,
    )
    .map_err(|_| Error::Limit("decode output size"))?;
    let mut writer = std::io::BufWriter::new(decode_output("-")?);
    writer.write_all(b"RGBV").map_err(io_error)?;
    for n in [width, height, num, den, end - start] {
        writer.write_all(&n.to_le_bytes()).map_err(io_error)?;
    }
    decoder.stream_sequence(start, end, |_tick, frame| {
        raw.clear();
        raw.extend(frame.iter().flatten());
        writer.write_all(&raw).map_err(io_error)?;
        writer.flush().map_err(io_error)?;
        Ok(())
    })?;
    Ok(())
}

/// A decode's RGBV destination: `-` is stdout (for `vvf play`, a player or
/// another encoder), anything else a new file, which must not exist.
fn decode_output(path: &str) -> Result<Box<dyn Write + Send>, Error> {
    if path == "-" {
        // Unlocked: the native writer path hands its writer to a thread.
        return Ok(Box::new(std::io::stdout()));
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)?;
    Ok(Box::new(file))
}

fn write(path: &str, bytes: &[u8]) -> Result<(), Error> {
    // Avoid silently destroying an existing source or result.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(io_error)
}
fn output(args: &[String]) -> Result<&str, Error> {
    args.windows(2)
        .find(|a| a[0] == "-o")
        .map(|a| a[1].as_str())
        .ok_or(Error::Invalid("missing -o output"))
}
fn option<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}
fn error_bound(args: &[String]) -> Result<u8, Error> {
    match args.windows(2).find(|a| a[0] == "--max-error") {
        Some(a) => a[1]
            .parse()
            .map_err(|_| Error::Invalid("--max-error must be 0..255")),
        None => Ok(0),
    }
}
fn positive_limit(
    args: &[String],
    flag: &str,
    message: &'static str,
) -> Result<Option<usize>, Error> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| {
            let value = pair[1]
                .parse::<usize>()
                .map_err(|_| Error::Invalid(message))?;
            if value == 0 {
                return Err(Error::Invalid(message));
            }
            Ok(value)
        })
        .transpose()
}
fn compile_limits(args: &[String], defaults: &Limits) -> Result<Limits, Error> {
    let mut limits = *defaults;
    if let Some(max_work) = positive_limit(args, "--max-work", "--max-work must be positive")? {
        limits.max_work = max_work;
    }
    if let Some(max_output) = positive_limit(
        args,
        "--max-output-bytes",
        "--max-output-bytes must be positive",
    )? {
        limits.max_output_bytes = max_output;
    }
    Ok(limits)
}
fn validate_options(args: &[String], allowed: &[(&str, bool)]) -> Result<(), Error> {
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let takes_value = allowed
            .iter()
            .find(|(f, _)| *f == flag)
            .map(|(_, v)| *v)
            .ok_or(Error::Invalid("unknown command option"))?;
        i += if takes_value { 2 } else { 1 };
        if i > args.len() {
            return Err(Error::Invalid("missing option value"));
        }
    }
    Ok(())
}
fn report(p: &Programme, size: usize) {
    let mut modes = [0usize; 4];
    let mut coefficient_bytes = 0;
    let mut gates = 0;
    for pixel in &p.pixels {
        for gate in pixel {
            gates += 1;
            match &gate.kind {
                GateKind::Constant => modes[0] += 1,
                GateKind::Linear { .. } => {
                    modes[1] += 1;
                    coefficient_bytes += 3;
                }
                GateKind::PiecewiseLinear { knots } => {
                    modes[2] += 1;
                    coefficient_bytes += 4 + knots.len() * 7;
                }
                GateKind::Raw { samples } => {
                    modes[3] += 1;
                    coefficient_bytes += 4 + samples.len() * 3;
                }
            }
        }
    }
    println!("dimensions={}x{} frames={} gates={} constant={} linear={} piecewise={} raw={} gate_bytes={} logical_coefficient_payload_bytes={} container_bytes={}",p.width,p.height,p.frame_count,gates,modes[0],modes[1],modes[2],modes[3],gates*12,coefficient_bytes,size);
}

/// Counts T3 can export from a field programme. A constant row run is a
/// maximal left-to-right span whose pixels are entirely `Constant` and share
/// one `(start, end)` sequence. A raw row run is the same span test for
/// pixels that contain a `Raw` gate. Sample values are not compared. Runs do
/// not cross rows. `constant_row_runs_ge16` uses the decoder block-header
/// minimum (`blocks.rs` `MIN_RUN`); shorter runs are still counted.
/// `constant_adjacent_same` is a pair of stored constant gates of one colour.
/// `constant_adjacent_step` is a pair whose colour changes. Neither pair is merged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct StructureCensus {
    constant_row_runs: u64,
    constant_row_pixels: u64,
    constant_row_runs_ge16: u64,
    constant_longest_run: u64,
    constant_gates: u64,
    constant_pixel_ticks: u64,
    constant_full_gates: u64,
    constant_adjacent_same: u64,
    constant_adjacent_step: u64,
    raw_row_runs: u64,
    raw_row_pixels: u64,
    raw_longest_run: u64,
    raw_gates: u64,
    raw_pixel_ticks: u64,
    raw_full_gates: u64,
    piecewise_gates: u64,
    motion_caches: usize,
}

fn structure_requested(tail: &[String]) -> bool {
    tail.iter().any(|flag| flag == "--structure")
}

fn refuse_structure(tail: &[String]) -> Result<(), Error> {
    if structure_requested(tail) {
        Err(Error::Invalid("--structure applies to a field programme"))
    } else {
        Ok(())
    }
}

fn kind_class(kind: &GateKind) -> u8 {
    match kind {
        GateKind::Constant => 0,
        GateKind::Linear { .. } => 1,
        GateKind::PiecewiseLinear { .. } => 2,
        GateKind::Raw { .. } => 3,
    }
}

fn same_schedule(seed: &[vvf_core::Gate], gates: &[vvf_core::Gate]) -> bool {
    seed.len() == gates.len()
        && seed.iter().zip(gates).all(|(seed_gate, gate)| {
            seed_gate.start == gate.start
                && seed_gate.end == gate.end
                && kind_class(&seed_gate.kind) == kind_class(&gate.kind)
        })
}

fn all_constant(gates: &[vvf_core::Gate]) -> bool {
    !gates.is_empty()
        && gates
            .iter()
            .all(|gate| matches!(gate.kind, GateKind::Constant))
}

fn any_raw(gates: &[vvf_core::Gate]) -> bool {
    gates
        .iter()
        .any(|gate| matches!(gate.kind, GateKind::Raw { .. }))
}

fn structure_census(scene: &Scene) -> Result<StructureCensus, Error> {
    let width = usize::try_from(scene.field.width).map_err(|_| Error::Limit("width"))?;
    let height = usize::try_from(scene.field.height).map_err(|_| Error::Limit("height"))?;
    let pixels = width.checked_mul(height).ok_or(Error::Limit("pixels"))?;
    if width == 0 || scene.field.pixels.len() != pixels {
        return Err(Error::Invalid("pixel programme count"));
    }
    let frames = scene.field.frame_count;
    let mut census = StructureCensus {
        motion_caches: scene.motion.len(),
        ..StructureCensus::default()
    };
    for row in scene.field.pixels.chunks_exact(width) {
        for schedule in row {
            for (index, gate) in schedule.iter().enumerate() {
                let ticks = u64::from(gate.end.saturating_sub(gate.start));
                let full = gate.start == 0 && gate.end.saturating_sub(gate.start) == frames;
                match &gate.kind {
                    GateKind::Constant => {
                        census.constant_gates += 1;
                        census.constant_pixel_ticks += ticks;
                        if full {
                            census.constant_full_gates += 1;
                        }
                        if let Some(previous) = index.checked_sub(1).map(|prior| &schedule[prior]) {
                            if matches!(previous.kind, GateKind::Constant) {
                                if previous.reference == gate.reference {
                                    census.constant_adjacent_same += 1;
                                } else {
                                    census.constant_adjacent_step += 1;
                                }
                            }
                        }
                    }
                    GateKind::Raw { .. } => {
                        census.raw_gates += 1;
                        census.raw_pixel_ticks += ticks;
                        if full {
                            census.raw_full_gates += 1;
                        }
                    }
                    GateKind::PiecewiseLinear { .. } => census.piecewise_gates += 1,
                    GateKind::Linear { .. } => {}
                }
            }
        }
        let mut x = 0;
        while x < width {
            if !all_constant(&row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            x += 1;
            while x < width && all_constant(&row[x]) && same_schedule(&row[start], &row[x]) {
                x += 1;
            }
            let len = u64::try_from(x - start).map_err(|_| Error::Limit("run"))?;
            census.constant_row_runs += 1;
            census.constant_row_pixels += len;
            if len >= 16 {
                census.constant_row_runs_ge16 += 1;
            }
            census.constant_longest_run = census.constant_longest_run.max(len);
        }
        let mut x = 0;
        while x < width {
            if !any_raw(&row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            x += 1;
            while x < width && any_raw(&row[x]) && same_schedule(&row[start], &row[x]) {
                x += 1;
            }
            let len = u64::try_from(x - start).map_err(|_| Error::Limit("run"))?;
            census.raw_row_runs += 1;
            census.raw_row_pixels += len;
            census.raw_longest_run = census.raw_longest_run.max(len);
        }
    }
    Ok(census)
}

/// Key intervals are the container's key index, one interval per stored key.
/// Programme mode has no index. This does not search the picture for cuts.
fn key_interval_export(
    keys: Option<&[u32]>,
    frame_count: u32,
) -> Result<(&'static str, u64), Error> {
    let Some(keys) = keys else {
        return Ok(("absent", 0));
    };
    if keys.windows(2).any(|pair| pair[0] >= pair[1]) || keys.iter().any(|key| *key >= frame_count)
    {
        return Err(Error::Invalid("key index"));
    }
    Ok((
        "present",
        u64::try_from(keys.len()).map_err(|_| Error::Limit("keys"))?,
    ))
}

fn report_structure(scene: &Scene, bytes: &[u8], limits: &Limits) -> Result<(), Error> {
    let census = structure_census(scene)?;
    let keys = key_frames(bytes, limits)?;
    let (index, intervals) = key_interval_export(keys.as_deref(), scene.field.frame_count)?;
    println!(
        "structure constant_row_runs={} constant_row_pixels={} constant_row_runs_ge16={} constant_longest_run={} constant_gates={} constant_pixel_ticks={} constant_full_gates={} constant_adjacent_same={} constant_adjacent_step={}",
        census.constant_row_runs,
        census.constant_row_pixels,
        census.constant_row_runs_ge16,
        census.constant_longest_run,
        census.constant_gates,
        census.constant_pixel_ticks,
        census.constant_full_gates,
        census.constant_adjacent_same,
        census.constant_adjacent_step
    );
    println!(
        "structure raw_row_runs={} raw_row_pixels={} raw_longest_run={} raw_gates={} raw_pixel_ticks={} raw_full_gates={}",
        census.raw_row_runs,
        census.raw_row_pixels,
        census.raw_longest_run,
        census.raw_gates,
        census.raw_pixel_ticks,
        census.raw_full_gates
    );
    println!("structure key_index={index} key_intervals={intervals}");
    println!(
        "structure piecewise_gates={} motion_caches={} legology=absent",
        census.piecewise_gates, census.motion_caches
    );
    Ok(())
}
/// The largest `--shift-error` (VVF-DMST-001 human review, 2026-12-11):
/// 0 perfect, 2-8 near UHD, 16 economic, 32-64 reserved for skip and
/// freeze avoidance; beyond 64 the damage is too great.
const MAX_SHIFT_ERROR: u8 = 64;

fn requested_profile(args: &[String]) -> Result<Option<ExpertProfile>, Error> {
    args.windows(2)
        .find(|pair| pair[0] == "--profile")
        .filter(|pair| !is_playback(&pair[1]))
        .map(|pair| {
            pair[1]
                .parse()
                .map_err(|_| Error::Unsupported("compiler profile"))
        })
        .transpose()
}

fn is_playback(profile: &str) -> bool {
    profile.eq_ignore_ascii_case("playback")
}

/// `--profile playback` (VVF-ELIM-001): a tiled lossless encode for the
/// least decode work. It is not an expert profile: tiled bricks run the
/// samples candidate only and never plan (`--no-programme`), so files may
/// be slightly larger (+0.016% on the 30 s 4K reference clip) where a
/// programme or native scene would have won. Decoding is unchanged.
fn playback_profile(args: &[String]) -> bool {
    args.windows(2)
        .find(|pair| pair[0] == "--profile")
        .is_some_and(|pair| is_playback(&pair[1]))
}

fn scene_options(args: &[String]) -> Result<SceneCompileOptions, Error> {
    let max_error = error_bound(args)?;
    if max_error != 0 && requested_profile(args)? == Some(ExpertProfile::Lossless) {
        return Err(Error::Invalid("lossless profile requires --max-error 0"));
    }
    if playback_profile(args) {
        if max_error != 0 {
            return Err(Error::Invalid("playback profile requires --max-error 0"));
        }
        if !args.iter().any(|a| a == "--tiled") {
            return Err(Error::Invalid("playback profile requires --tiled"));
        }
    }
    let mut pixels = CompileOptions {
        max_error,
        ..CompileOptions::default()
    };
    if let Some(max_work) = positive_limit(args, "--max-work", "--max-work must be positive")? {
        pixels.max_work = max_work;
    }
    pixels.piecewise = args.iter().any(|a| a == "--piecewise");
    // Scene-level temporal searches are intended for animation and other
    // deliberately staged sources. Keep ordinary CLI encodes on the native
    // field path unless the caller opts in with --animation.
    let animation = args.iter().any(|a| a == "--animation");
    Ok(SceneCompileOptions {
        pixels,
        motion_cache: animation && !args.iter().any(|a| a == "--no-motion"),
        shared_functions: !args.iter().any(|a| a == "--no-shared-functions"),
        subspacing: !args.iter().any(|a| a == "--no-subspacing"),
        regions: !args.iter().any(|a| a == "--no-regions"),
        curve_fitting: animation && !args.iter().any(|a| a == "--no-curve-fitting"),
        gain_curves: animation && !args.iter().any(|a| a == "--no-gain-curves"),
        regional_gain: animation && !args.iter().any(|a| a == "--no-regional-gain"),
        dcss: !args.iter().any(|a| a == "--no-dcss"),
        null_classing: !args.iter().any(|a| a == "--no-null-classing"),
        max_break_diff_depth: match args.windows(2).find(|a| a[0] == "--max-break-diff-depth") {
            Some(a) => {
                let depth = a[1]
                    .parse()
                    .map_err(|_| Error::Invalid("--max-break-diff-depth must be 0..2"))?;
                if animation {
                    depth
                } else {
                    0
                }
            }
            None if animation => 2,
            None => 0,
        },
    })
}

/// Encodes `scene` as the CLI's output file. With `--profile`, the expert
/// registry measures every candidate. With `--zones`, the zonal layout is
/// written as requested. Otherwise (the default path, VVF-TD-004 Phase 5) the
/// native file is the reference and the version 13 candidates (programme,
/// gate-sparse re-plan, samples) are measured against it; the smaller
/// complete file wins, ties keep the native file, and `--no-entropy-coding`
/// ablates. `reconstruction`, when given, must be exactly what `scene`
/// decodes to (a lossless compile's source); otherwise the scene is decoded.
/// [`encode_selected_base`], then, with `--zone-tree`, the version 15
/// zone-tree candidate (VVF-TD-002 Phase 03), kept only when smaller.
fn encode_selected(
    scene: &Scene,
    field_only: Option<&Scene>,
    reconstruction: Option<&vvf_core::Video>,
    options: &SceneCompileOptions,
    args: &[String],
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let bytes = encode_selected_base(scene, field_only, reconstruction, options, args, limits)?;
    if !args.iter().any(|arg| arg == "--zone-tree") {
        return Ok(bytes);
    }
    let remaining = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(bytes.capacity()),
        ..*limits
    };
    let entropy = !args.iter().any(|arg| arg == "--no-entropy-coding");
    let (bytes, report) =
        vvf_compiler::zoned::select_zone_tree(scene, bytes, options, entropy, &remaining)?;
    println!(
        "zone_tree={} zones={} candidate_bytes={:?} current_bytes={} reason={}",
        if report.admitted {
            "selected"
        } else {
            "retained"
        },
        report.zones,
        report.candidate_bytes,
        report.current_bytes,
        report.reason
    );
    Ok(bytes)
}

/// Whether the compile keeps the field-only scene a native-size stage
/// displaced: under a profile (expert selection over both scenes) and on the
/// default path whenever it measures version 13 candidates.
fn retains_field_only(args: &[String]) -> Result<bool, Error> {
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    Ok(requested_profile(args)?.is_some() || !(has("--zones") || has("--no-entropy-coding")))
}

fn encode_selected_base(
    scene: &Scene,
    field_only: Option<&Scene>,
    reconstruction: Option<&vvf_core::Video>,
    options: &SceneCompileOptions,
    args: &[String],
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let encoding = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let profile = requested_profile(args)?;
    if let Some(profile) = profile {
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        // Cached decoding only accelerates the native and zonal layouts, so it
        // restricts selection to them; the ablation flags drop one expert each.
        let enabled: Vec<_> = if has("--cache-zones") {
            EXPERT_REGISTRY[..2].to_vec()
        } else {
            EXPERT_REGISTRY
                .iter()
                .copied()
                .filter(|expert| {
                    !(expert.id == PROPERTY_VIDEO.id && has("--no-property-video")
                        || expert.id == TEMPORAL_BREAKS.id && has("--no-temporal-breaks")
                        || expert.id == HYBRID_DOT_LINE.id && has("--no-hdls")
                        || expert.id == HYBRID_SCOPED_DOTS.id
                            && (has("--no-hdls") || has("--no-hdls-scopes"))
                        || expert.id == ENTROPY_CODED.id && has("--no-entropy-coding"))
                })
                .collect()
        };
        let selected = if let Some(field_only) = field_only {
            select_encoding_over_scenes(
                &[scene, field_only],
                &encoding,
                &profile,
                limits,
                &enabled,
            )?
        } else {
            select_encoding_with_experts(scene, &encoding, &profile, limits, &enabled)?
        };
        println!(
            "expert={} expert_version={} reference_bytes={} selected_bytes={}",
            selected.expert.id,
            selected.expert.version,
            selected.reference_bytes,
            selected.bytes.len()
        );
        for candidate in &selected.candidates {
            println!(
                "candidate={} eligible={} measured_bytes={:?} reason={:?}",
                candidate.expert.id, candidate.eligible, candidate.bytes, candidate.reason
            );
        }
        Ok(selected.bytes)
    } else if args.iter().any(|arg| arg == "--zones") {
        encode_zonal_scene(scene, &encoding, limits)
    } else {
        let native = encode_scene(scene, &encoding, limits)?;
        if args.iter().any(|arg| arg == "--no-entropy-coding") {
            return Ok(native);
        }
        let remaining = Limits {
            max_output_bytes: limits.max_output_bytes.saturating_sub(native.capacity()),
            ..*limits
        };
        // Version 13 codes only field-only programmes, so the field-only
        // scene a native-size stage displaced is coded too (coded-size stage
        // selection, as in tiled bricks and under the profiles).
        let scenes: Vec<&Scene> = std::iter::once(scene).chain(field_only).collect();
        match vvf_compiler::coded::encode_coded_over(&scenes, reconstruction, &remaining) {
            Ok(coded) if coded.len() < native.len() => {
                println!(
                    "entropy_coded=selected native_bytes={} coded_bytes={}",
                    native.len(),
                    coded.len()
                );
                Ok(coded)
            }
            Ok(coded) => {
                println!(
                    "entropy_coded=retained native_bytes={} coded_bytes={}",
                    native.len(),
                    coded.len()
                );
                Ok(native)
            }
            // A candidate that exceeds the limits is skipped, as under the
            // profiles; the native reference always remains.
            Err(Error::Limit(limit)) => {
                println!(
                    "entropy_coded=skipped reason=resource-limit limit={limit:?} native_bytes={}",
                    native.len()
                );
                Ok(native)
            }
            Err(error) => Err(error),
        }
    }
}

enum Playback {
    Zoned(vvf_decoder::zoned::ZonedDecoder),
    Cidm(CidmDecoder),
    Hybrid(HybridDecoder),
    Scoped(ScopedDecoder),
    Standard(Decoder),
    Cached(ZonalDecoder),
    Properties(PropertyDecoder),
    Temporal(TemporalDecoder),
}

impl Playback {
    fn open(bytes: &[u8], cached: bool, limits: Limits) -> Result<Self, Error> {
        if bytes.get(4..6) == Some(&ZONED_VERSION.to_le_bytes()) {
            return Ok(Self::Zoned(vvf_decoder::zoned::ZonedDecoder::new(
                parse_zone_tree(bytes, &limits)?,
                limits,
            )?));
        }
        if bytes.get(4..6) == Some(&11u16.to_le_bytes()) {
            if cached {
                eprintln!(
                    "vvf: --cache-zones ignored; CIDM scenes decode with their geometric decoder"
                );
            }
            return Ok(Self::Cidm(CidmDecoder::new(
                parse_cidm(bytes, &limits)?,
                limits,
            )?));
        }
        if is_scoped(bytes) {
            return Ok(Self::Scoped(ScopedDecoder::new(
                parse_scoped(bytes, &limits)?,
                limits,
            )?));
        }
        if bytes.get(4..6) == Some(&10u16.to_le_bytes()) {
            return Ok(Self::Hybrid(HybridDecoder::new(
                parse_hybrid(bytes, &limits)?,
                limits,
            )?));
        }
        if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
            if cached {
                eprintln!(
                    "vvf: --cache-zones ignored; property videos decode with their property decoder"
                );
            }
            return Ok(Self::Properties(PropertyDecoder::new(
                parse_property_video(bytes, &limits)?,
                limits,
            )?));
        }
        if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
            if cached {
                eprintln!(
                    "vvf: --cache-zones ignored; temporal scenes decode with their temporal decoder"
                );
            }
            return Ok(Self::Temporal(TemporalDecoder::new(
                parse_temporal_scene(bytes, &limits)?,
                limits,
            )?));
        }
        let scene = parse_scene(bytes, &limits)?;
        if !cached {
            return Ok(Self::Standard(standard_decoder(scene, limits)?));
        }
        // The cache is a bounded accelerator for field-only programmes.
        // Scenes and resources it cannot represent fall back to the standard
        // decoder instead of rejecting reconstruction the reference accepts.
        if scene.gain.is_some() || scene.modulation.is_some() || !scene.motion.is_empty() {
            eprintln!(
                "vvf: --cache-zones scene uses gain, modulation or motion; decoding with the standard decoder"
            );
            return Ok(Self::Standard(standard_decoder(scene, limits)?));
        }
        match ZonalDecoder::new(scene.field, limits) {
            Ok(decoder) => Ok(Self::Cached(decoder)),
            Err(Error::Limit(reason)) => {
                eprintln!(
                    "vvf: --cache-zones exceeded a limit ({reason}); decoding with the standard decoder"
                );
                let scene = parse_scene(bytes, &limits)?;
                Ok(Self::Standard(standard_decoder(scene, limits)?))
            }
            Err(error) => Err(error),
        }
    }

    fn frame_count(&self) -> u32 {
        match self {
            Self::Zoned(decoder) => decoder.frame_count(),
            Self::Cidm(decoder) => decoder.scene().cameras.len() as u32,
            Self::Hybrid(decoder) => decoder.field().frame_count,
            Self::Scoped(decoder) => decoder.field().frame_count,
            Self::Standard(decoder) => decoder.programme().frame_count,
            Self::Cached(decoder) => decoder.programme().frame_count,
            Self::Properties(decoder) => decoder.video().frame_count,
            Self::Temporal(decoder) => decoder.scene().base.field.frame_count,
        }
    }

    fn decode_sequence(&mut self, start: u32, end: u32) -> Result<vvf_core::Video, Error> {
        match self {
            Self::Zoned(decoder) => decoder.decode_sequence(start, end),
            Self::Cidm(decoder) => decoder.decode_sequence(start, end),
            Self::Hybrid(decoder) => decoder.decode_sequence(start, end),
            Self::Scoped(decoder) => decoder.decode_sequence(start, end),
            Self::Standard(decoder) => decoder.decode_sequence(start, end),
            Self::Cached(decoder) => decoder.decode_sequence(start, end),
            Self::Properties(decoder) => decoder.decode_sequence(start, end),
            Self::Temporal(decoder) => decoder.decode_sequence(start, end),
        }
    }

    /// Heap bytes the decoder keeps for the parsed container. The temporal
    /// decoder's layer is not measured; its base scene is.
    fn resident_bytes(&self) -> Result<usize, Error> {
        Ok(match self {
            Self::Zoned(decoder) => decoder.resident_bytes()?,
            Self::Cidm(decoder) => decoder.resident_bytes(),
            Self::Hybrid(decoder) => decoder.resident_bytes(),
            Self::Scoped(decoder) => decoder.resident_bytes(),
            Self::Standard(decoder) => vvf_execution::scene_bytes(decoder.scene())?,
            Self::Cached(decoder) => {
                let programme = decoder.programme();
                let mut bytes =
                    programme.pixels.capacity() * std::mem::size_of::<Vec<vvf_core::Gate>>();
                for schedule in &programme.pixels {
                    bytes = bytes
                        .checked_add(vvf_execution::schedule_bytes(schedule)?)
                        .ok_or(Error::Limit("decoder residency"))?;
                }
                bytes
            }
            Self::Properties(decoder) => decoder.video().allocation_bytes()?,
            Self::Temporal(decoder) => vvf_execution::scene_bytes(&decoder.scene().base)?,
        })
    }

    fn decode_frame(&mut self, timestamp: u32) -> Result<Vec<vvf_core::Rgb>, Error> {
        match self {
            Self::Zoned(decoder) => decoder.decode_frame(timestamp),
            Self::Cidm(decoder) => decoder.decode_frame(timestamp),
            Self::Hybrid(decoder) => decoder.decode_frame(timestamp),
            Self::Scoped(decoder) => decoder.decode_frame(timestamp),
            Self::Standard(decoder) => decoder.decode_frame(timestamp),
            Self::Cached(decoder) => decoder.decode_frame(timestamp),
            Self::Properties(decoder) => decoder.decode_frame(timestamp),
            Self::Temporal(decoder) => decoder.decode_frame(timestamp),
        }
    }

    /// Reports zone-cache counters, to stderr when stdout carries frames.
    fn report_cache(&self, operation: &str, to_stderr: bool) {
        if let Self::Cached(decoder) = self {
            let stats = decoder.stats();
            let report = format!(
                "cache_operation={} gate_evaluations={} cache_hits={} pixel_writes={}",
                operation, stats.gate_evaluations, stats.cache_hits, stats.pixel_writes
            );
            if to_stderr {
                eprintln!("{report}");
            } else {
                println!("{report}");
            }
        }
    }
}

/// Inspect lines for a version 15 zone tree.
fn report_zone_tree(tree: &vvf_core::zone_tree::ZoneTree, bytes: usize) -> Result<(), Error> {
    let nested = tree
        .zones
        .iter()
        .filter(|zone| {
            matches!(
                zone.payload,
                vvf_core::zone_tree::ZonePayload::Nested { .. }
            )
        })
        .count();
    println!(
        "wire_version=15 dimensions={}x{} frames={} container_bytes={} zones={} fill_zones={} nested_zones={} background={:?}",
        tree.width,
        tree.height,
        tree.frame_count,
        bytes,
        tree.zones.len(),
        tree.zones.len() - nested,
        nested,
        tree.background
    );
    Ok(())
}

/// Reports an encoded scene. `limits` must be those the container was
/// produced or read under, so the report parses whatever was admitted.
fn report_scene(
    scene: &Scene,
    bytes: &[u8],
    options: Option<&SceneCompileOptions>,
    limits: &Limits,
) -> Result<(), Error> {
    if bytes.get(4..6) == Some(&ZONED_VERSION.to_le_bytes()) {
        return report_zone_tree(&parse_zone_tree(bytes, limits)?, bytes.len());
    }
    if is_scoped(bytes) {
        return report_scoped(&parse_scoped(bytes, limits)?, bytes.len());
    }
    if bytes.get(4..6) == Some(&10u16.to_le_bytes()) {
        return report_hybrid(&parse_hybrid(bytes, limits)?, bytes.len());
    }
    if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
        return report_properties(&parse_property_video(bytes, limits)?, bytes.len());
    }
    if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
        return report_temporal(bytes, limits);
    }
    report(&scene.field, bytes.len());
    let stats = inspect_scene(bytes, limits)?;
    let version = stats.wire_version;
    println!("zones={} zone_bytes={}", stats.zones, stats.zone_bytes);
    let motion_samples: usize = scene.motion.iter().map(|cache| cache.pixels.len()).sum();
    println!(
        "wire_version={} motion_caches={} motion_visual_samples={}",
        version,
        scene.motion.len(),
        motion_samples
    );
    if let Some(mode) = coded_mode(bytes) {
        let keys = key_frames(bytes, limits)?.map_or(0, |keys| keys.len());
        println!("coded_mode={mode} keys={keys}");
    }
    println!(
        "dictionary_entries={} dictionary_bytes={} dictionary_references={} motion_bytes={}",
        stats.dictionary_entries,
        stats.dictionary_bytes,
        stats.dictionary_references,
        stats.motion_bytes
    );
    println!(
        "subspace_rows={} subspace_regions={} subspace_bytes={}",
        stats.subspace_rows, stats.subspace_regions, stats.subspace_bytes
    );
    println!(
        "modulation_curves={} modulation_bytes={}",
        stats.modulation_curves, stats.modulation_bytes
    );
    let (knots, parents) = scene.modulation.as_ref().map_or((0, 0), |m| {
        (
            m.curves.iter().map(|c| c.knots.len()).sum::<usize>(),
            m.curves.iter().filter(|c| c.parent.is_some()).count(),
        )
    });
    println!("modulation_knots={} modulation_parents={}", knots, parents);
    println!(
        "gain_knots={} gain_bytes={}",
        stats.gain_knots, stats.gain_bytes
    );
    println!(
        "dcss_bytes={} null_references={}",
        stats.dcss_bytes, stats.null_references
    );
    if let Some(options) = options {
        println!(
            "shared_functions_enabled={} motion_enabled={} subspacing_enabled={} max_break_diff_depth={} curve_fitting_enabled={} gain_curves_enabled={} dcss_enabled={} null_classing_enabled={}",
            options.shared_functions, options.motion_cache, options.subspacing, options.max_break_diff_depth, options.curve_fitting, options.gain_curves, options.dcss, options.null_classing
        );
    }
    Ok(())
}

fn report_temporal(bytes: &[u8], limits: &Limits) -> Result<(), Error> {
    let stats = inspect_temporal_scene(bytes, limits)?;
    println!(
        "wire_version=8 container_bytes={} base_wire_version={} curv_bytes={} brks_bytes={} root_knots={} zones={} populations={} break_rules={}",
        bytes.len(),
        stats.base.wire_version,
        stats.curv_bytes,
        stats.brks_bytes,
        stats.root_knots,
        stats.zones,
        stats.populations,
        stats.rules
    );
    Ok(())
}

fn report_properties(
    video: &vvf_core::property_video::PropertyVideo,
    bytes: usize,
) -> Result<(), Error> {
    println!("wire_version=9 dimensions={}x{} frames={} container_bytes={} property_scopes={} property_definitions={} break_rules={} property_patches={}",
        video.width,video.height,video.frame_count,bytes,video.scopes.len(),video.definitions.len(),video.breaks.len(),video.patches.len());
    Ok(())
}
fn report_hybrid(field: &vvf_core::hdls::HybridField, bytes: usize) -> Result<(), Error> {
    println!("wire_version=10 dimensions={}x{} frames={} container_bytes={} persistent_dots={} pixel_lines={} resident_bytes={}",
        field.width, field.height, field.frame_count, bytes,
        field.dots.len() - field.line_pixels.len(), field.line_pixels.len(), field.allocation_bytes()?);
    Ok(())
}

fn report_scoped(scoped: &vvf_core::hdls_scopes::ScopedField, bytes: usize) -> Result<(), Error> {
    let field = &scoped.field;
    let scopes = &scoped.scopes;
    println!("wire_version=10 hdls_scopes=1 dimensions={}x{} frames={} container_bytes={} persistent_dots={} scoped_dots={} scope_intervals={} scope_samples={} pixel_lines={} resident_bytes={}",
        field.width, field.height, field.frame_count, bytes,
        field.dots.len() - field.line_pixels.len() - scopes.pixels.len(), scopes.pixels.len(),
        scopes.intervals.len(), scopes.samples.len(), field.line_pixels.len(), scoped.allocation_bytes()?);
    Ok(())
}

fn report_cidm(scene: &vvf_core::cidm::CidmScene, bytes: usize) -> Result<(), Error> {
    println!("wire_version=11 dimensions={}x{} frames={} container_bytes={} cidm_planes={} texture_samples={} residuals={} resident_bytes={}",
        scene.width, scene.height, scene.cameras.len(), bytes, scene.planes.len(),
        scene.planes.iter().map(|plane| plane.texture.len()).sum::<usize>(),
        scene.residuals.len(), scene.allocation_bytes()?);
    Ok(())
}

fn decode_paged(
    path: &str,
    destination: &str,
    cache_bytes: usize,
    limits: &Limits,
) -> Result<(), Error> {
    const WRITE_BYTES: usize = 768;
    let decode_limits = Limits {
        max_output_bytes: limits
            .max_output_bytes
            .checked_sub(WRITE_BYTES)
            .ok_or(Error::Limit("HDLS output scratch"))?,
        ..*limits
    };
    let archive = open_hybrid_archive(
        fs::File::open(path).map_err(io_error)?,
        DEFAULT_TILE_PIXELS,
        &decode_limits,
    )?;
    let mut decoder = PagedHybridDecoder::new(archive, cache_bytes, decode_limits)?;
    let index = decoder.index();
    let metadata = [
        index.width,
        index.height,
        index.timebase_num,
        index.timebase_den,
        index.frame_count,
    ];
    let size = index
        .pixel_count()?
        .checked_mul(index.frame_count as usize)
        .and_then(|n| n.checked_mul(3))
        .and_then(|n| n.checked_add(24))
        .ok_or(Error::Limit("source bytes"))?;
    if size > limits.max_file_bytes {
        return Err(Error::Limit("source bytes"));
    }
    let mut writer: Option<fs::File> = None;
    let mut buffer = [0; WRITE_BYTES];
    decoder.decode_sequence_to_sink(0, metadata[4], |_, frame| {
        if writer.is_none() {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(destination)
                .map_err(io_error)?;
            file.write_all(b"RGBV").map_err(io_error)?;
            for n in metadata {
                file.write_all(&n.to_le_bytes()).map_err(io_error)?;
            }
            writer = Some(file);
        }
        let file = writer
            .as_mut()
            .ok_or(Error::Invalid("HDLS output writer"))?;
        for chunk in frame.chunks(WRITE_BYTES / 3) {
            for (i, colour) in chunk.iter().enumerate() {
                buffer[i * 3..i * 3 + 3].copy_from_slice(colour);
            }
            file.write_all(&buffer[..chunk.len() * 3])
                .map_err(io_error)?;
        }
        Ok(())
    })?;
    let stats = decoder.stats();
    println!("residency=file-backed cache_bytes={} resident_bytes={} tile_loads={} cache_hits={} evictions={} source_bytes={} line_evaluations={} pixel_writes={}",
        decoder.cache_bytes(), decoder.resident_bytes(), stats.tile_loads, stats.cache_hits,
        stats.evictions, stats.source_bytes, stats.line_evaluations, stats.pixel_writes);
    Ok(())
}

pub(crate) fn run() -> Result<(), Error> {
    let args: Vec<_> = env::args().skip(1).collect();
    shadow::run(args, run_observed)
}

fn run_observed(args: Vec<String>) -> Result<(), Error> {
    if args
        .first()
        .is_some_and(|a| a == "audio-encode" || a == "audio-decode")
    {
        return audio::run(&args);
    }
    let limits = Limits::default();
    if args.first().is_some_and(|arg| arg == "--version") {
        println!(
            "vvf {} reference-v0/v2/v3/v4/v5/v6/v7/v8/v9/v10/v11/v12 experimental",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.is_empty() || args[0] == "--help" {
        println!("Audio: vvf audio-encode input.pcm -o output.vvfa --rate 48000 --channels 2 [--format i32|f32-bits] [--no-sse] [--no-trp] [--no-aadc] [--no-psdr] [--block-frames N] [--max-samples N] [--max-bytes N]");
        println!("Shadow expenditure: encode/decode/verify ... --shadow-ledger new-report.jsonl [--shadow-events 1..65536] (advisory only; telemetry memory reported separately)");
        println!("Audio: vvf audio-decode input.vvfa -o output.pcm [--max-samples N] [--max-bytes N] (little-endian 32-bit samples)");
        println!(
            "Source HDLS candidate: vvf encode input.rgbv -o output.vvf --hdls-source [--no-hdls-scopes] [--no-hdls]"
        );
        println!("Spatial depth: vvf spatial-pack COLOR.vvf DEPTH.u16 OUTPUT.vvfs | spatial-info COLOR.vvf INPUT.vvfs | spatial-extract COLOR.vvf INPUT.vvfs OUTPUT.u16");
        println!("Playback: {}", play::USAGE);
        println!("Transcode: {}", transcode::USAGE);
        println!("Experimental work scalar: vvf decode input.vvf -o output.rgbv --decode-n 0..64 (0 exact; suffix-hold-v1; no pixel-error bound)");
        println!("Adaptive tiled decode: vvf decode input.vvf -o output.rgbv [--afro-device-fps N | --no-afro] [--afro-prepared] [--window-frames N] [--workers N] [--max-output-bytes N]");
        println!("File-backed v10 decoding: vvf decode input.vvf -o output.rgbv --hdls-cache-bytes N [--max-output-bytes N] [--max-work N]");
        println!("Optional exact field acceleration: vvf decode input.vvf -o output.rgbv --backend scalar|packed|gpu|auto (build with acceleration or gpu feature)");
        println!("CIDM experiment: vvf encode-cidm input.rgbv --geometry seed.vvf -o output.vvf [--max-error 0..255] [--max-work N] [--max-output-bytes N]");
        println!("VVF 0.0.1 experimental Sprint002 + SS-1 + modulation + DCSS/nulls\nvvf generate static|gradient|flash|cut|noise|repeat|moving|overlap|two-objects|illumination|exceptions|correlated|exposure|colour-gain|columns|baseshift -o input.rgbv\nvvf encode input.rgbv|- -o output.vvf [--max-error 0..255] [--max-work N] [--max-output-bytes N] [--profile balanced|lossless|storage|playback (playback: --tiled, lossless)] [--animation] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-regions] [--no-curve-fitting] [--no-gain-curves] [--zones] [--no-property-video] [--no-temporal-breaks] [--no-hdls] [--no-hdls-scopes] [--no-entropy-coding] [--no-dcss] [--no-null-classing] [--max-break-diff-depth 0..2] [--memory-budget N[KiB|MiB|GiB] (512MiB..8GiB, default 1GiB) | --memory-budget dynamic | --memory-profile consumer|balanced|performance|workstation] [--key-interval N] [--zone-tree] [--tiled [--tile-edge N] [--window-frames N] [--span-frames N] [--spill-dir DIR] [--spill-quota BYTES] [--spill-memory BYTES] [--no-span-overlap] [--no-tail-order] [--tail-lookahead] [--no-late-help] [--no-plan-reuse] [--no-spill] [--workers 1..64] [--no-candidate-exclusion] [--winner-ranking | --no-winner-ranking] [--rank-log PATH] [--footprint-quota active|proven|projected] [--snapshot PATH [--snapshot-interleave]] [--piecewise] [--block-samples] [--copy-blocks] [--copy-edge 8|16] [--cut-rule estimate|none|calibrated] [--lean] [--golomb] [--shift-error 1..64 (lossy; with --copy-edge 8 --golomb)] [--refined-samples energy|blend|both] [--no-programme]]\nvvf decode input.vvf -o reconstructed.rgbv|- [--cache-zones] [--window-frames N (tiled)] [--workers 1..64 (tiled)] [--start N] [--end N] [--memory-envelope 64MiB..64GiB|dynamic [--host-reserve SIZE] [--dme-log PATH] (tiled, progressive)]\nvvf inspect input.vvf|input.rgbv|- [--gates] [--functions] [--motion] [--max-work N] [--max-output-bytes N]\nvvf verify input.vvf [--conformance] [--source input.rgbv|- [--max-error 0..255]] [--max-work N] [--max-output-bytes N] [--window-frames N (tiled)] [--workers 1..64 (tiled)]\nvvf benchmark input.rgbv [--profile balanced|lossless|storage] [--animation] [--cache-zones] [--max-error 0..255] [--max-work N] [--max-output-bytes N] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-regions] [--no-curve-fitting] [--no-gain-curves] [--zones] [--no-property-video] [--no-temporal-breaks] [--no-hdls] [--no-hdls-scopes] [--no-entropy-coding] [--no-dcss] [--no-null-classing] [--max-break-diff-depth 0..2] [--piecewise]\nConventional lossless comparison: python3 tools/benchmark.py --vvf PATH --output DIR");
        return Ok(());
    }
    if args.len() < 2 {
        return Err(Error::Invalid("missing input/source"));
    }
    if matches!(args[0].as_str(), "spatial-pack" | "spatial-info" | "spatial-extract") {
        return spatial::run(&args, &limits);
    }
    let tail = &args[2..];
    match args[0].as_str() {
        "encode-cidm" => {
            validate_options(
                tail,
                &[
                    ("-o", true),
                    ("--geometry", true),
                    ("--max-error", true),
                    ("--max-work", true),
                    ("--max-output-bytes", true),
                ],
            )?;
            let limits = compile_limits(tail, &limits)?;
            let geometry_path = tail
                .windows(2)
                .find(|a| a[0] == "--geometry")
                .map(|a| a[1].as_str())
                .ok_or(Error::Invalid("missing --geometry seed.vvf"))?;
            let geometry = parse_cidm(&read(geometry_path, &limits)?, &limits)?;
            let source = read_source(&args[1], &limits)?;
            let max_error = error_bound(tail)?;
            let options = CompileOptions {
                max_error,
                max_work: limits.max_work,
                ..CompileOptions::default()
            };
            let reference = vvf_container::encode(
                &vvf_compiler::compile(&source, &options, &limits)?,
                &limits,
            )?;
            let outcome = vvf_compiler::cidm::compile_cidm(
                &source,
                &[geometry],
                max_error,
                reference.len(),
                &limits,
            )?;
            let selected = outcome.bytes.is_some();
            let bytes = outcome.bytes.as_deref().unwrap_or(&reference);
            let mut playback = Playback::open(bytes, false, limits)?;
            let decoded = playback.decode_sequence(0, playback.frame_count())?;
            if quality(&source.frames, &decoded.frames)?.max_error > max_error {
                return Err(Error::Invalid("CIDM compiler error bound violated"));
            }
            write(output(tail)?, bytes)?;
            println!("cidm_selected={} native_reference_bytes={} output_bytes={} candidate_bytes={:?} residuals={}",
                selected, reference.len(), bytes.len(), outcome.report.candidate_bytes, outcome.report.residual_count);
            for (plane, confidence) in outcome.report.confidence.iter().enumerate() {
                println!(
                    "plane={} observations={} matches={} confidence_q16={} max_channel_error={}",
                    plane,
                    confidence.observations,
                    confidence.matches,
                    confidence.confidence_q16(),
                    confidence.max_channel_error
                );
            }
        }
        "generate" => {
            validate_options(tail, &[("-o", true)])?;
            write(
                output(tail)?,
                &source_encode(&synthetic(&args[1])?, &limits)?,
            )?;
        }
        "encode" => {
            validate_options(
                tail,
                &[
                    ("-o", true),
                    ("--max-error", true),
                    ("--max-work", true),
                    ("--max-output-bytes", true),
                    ("--profile", true),
                    ("--animation", false),
                    ("--no-shared-functions", false),
                    ("--no-subspacing", false),
                    ("--no-regions", false),
                    ("--no-curve-fitting", false),
                    ("--no-gain-curves", false),
                    ("--no-regional-gain", false),
                    ("--no-motion", false),
                    ("--zones", false),
                    ("--zone-tree", false),
                    ("--no-property-video", false),
                    ("--no-temporal-breaks", false),
                    ("--no-hdls", false),
                    ("--no-hdls-scopes", false),
                    ("--no-entropy-coding", false),
                    ("--hdls-source", false),
                    ("--no-dcss", false),
                    ("--no-null-classing", false),
                    ("--max-break-diff-depth", true),
                    ("--memory-budget", true),
                    ("--memory-profile", true),
                    ("--tiled", false),
                    ("--tile-edge", true),
                    ("--window-frames", true),
                    ("--no-spill", false),
                    ("--spill-dir", true),
                    ("--spill-quota", true),
                    ("--spill-search", false),
                    ("--spill-memory", true),
                    ("--no-span-overlap", false),
                    ("--no-tail-order", false),
                    ("--tail-lookahead", false),
                    ("--no-late-help", false),
                    ("--no-plan-reuse", false),
                    ("--no-candidate-exclusion", false),
                    ("--winner-ranking", false),
                    ("--no-winner-ranking", false),
                    ("--rank-log", true),
                    ("--footprint-quota", true),
                    ("--snapshot", true),
                    ("--snapshot-keep", false),
                    ("--snapshot-interleave", false),
                    ("--piecewise", false),
                    ("--block-samples", false),
                    ("--copy-blocks", false),
                    ("--copy-edge", true),
                    ("--cut-rule", true),
                    ("--lean", false),
                    ("--golomb", false),
                    ("--shift-error", true),
                    ("--refined-samples", true),
                    ("--no-programme", false),
                    ("--span-frames", true),
                    ("--workers", true),
                    ("--key-interval", true),
                ],
            )?;
            let limits = compile_limits(tail, &limits)?;
            requested_profile(tail)?;
            // Research (VVF-MSC-001 P1): samples candidates use the
            // block-samples modes. The output is not a version 13 file.
            let copy_edge = match tail.iter().position(|a| a == "--copy-edge") {
                Some(i) => match tail.get(i + 1).map(String::as_str) {
                    Some("8") => 8,
                    Some("16") => 16,
                    _ => return Err(vvf_core::Error::Invalid("--copy-edge must be 8 or 16")),
                },
                None if tail.iter().any(|a| a == "--copy-blocks") => 16,
                None => 0,
            };
            if copy_edge > 0 || tail.iter().any(|a| a == "--block-samples") {
                vvf_container::coded::set_block_samples(true);
            }
            // Research (VVF-RT30-001): no bias correction (modes 9 and 10,
            // with --copy-edge 8).
            if tail.iter().any(|a| a == "--lean") {
                vvf_container::coded::set_lean(true);
            }
            // Research (VVF-RT30-001): sized colour residuals (modes 11 and
            // 12, with --copy-edge 8; no bias correction).
            if tail.iter().any(|a| a == "--golomb") {
                vvf_container::coded::set_golomb(true);
            }
            // Research (VVF-DMST-001 P1): lossy shift regions (modes 13 and
            // 14) with every sample within N of the source. Tiled, with
            // --copy-edge 8 --golomb; the spill stays exact. N is at most
            // 64: past it the user's review found the damage too great
            // (stale content persists as ghost trails).
            if let Some(i) = tail.iter().position(|a| a == "--shift-error") {
                let error = tail
                    .get(i + 1)
                    .and_then(|v| v.parse::<u8>().ok())
                    .filter(|&e| (1..=MAX_SHIFT_ERROR).contains(&e))
                    .ok_or(Error::Invalid("--shift-error must be 1..64"))?;
                if copy_edge != 8
                    || !tail.iter().any(|a| a == "--golomb")
                    || !tail.iter().any(|a| a == "--tiled")
                {
                    return Err(Error::Invalid(
                        "--shift-error requires --tiled --copy-edge 8 --golomb",
                    ));
                }
                vvf_container::coded::set_shift_error(error);
            }
            // VVF-ELIM-001 P1b: lossless bricks never plan; only the samples
            // candidate is coded. Files grow where a programme would have
            // won. On under `--profile playback`; `--no-programme` is the
            // research switch for the same behaviour.
            if playback_profile(tail) || tail.iter().any(|a| a == "--no-programme") {
                vvf_compiler::coded::set_skip_programme(true);
            }
            // Research (VVF-RT30-001): how block-samples encoders cut.
            if let Some(i) = tail.iter().position(|a| a == "--cut-rule") {
                let rule = match tail.get(i + 1).map(String::as_str) {
                    Some("estimate") => 0,
                    Some("none") => 1,
                    Some("calibrated") => 2,
                    _ => {
                        return Err(vvf_core::Error::Invalid(
                            "--cut-rule must be estimate, none or calibrated",
                        ))
                    }
                };
                vvf_container::coded::set_cut_rule(rule);
            }
            // Research (VVF-FDR-001 §7): samples candidates (modes 1 and 2)
            // with energy contexts, the blend predictor, or both (modes 15
            // to 20). Not with the block-samples modes.
            if let Some(i) = tail.iter().position(|a| a == "--refined-samples") {
                let (energy, blend) = match tail.get(i + 1).map(String::as_str) {
                    Some("energy") => (true, false),
                    Some("blend") => (false, true),
                    Some("both") => (true, true),
                    _ => {
                        return Err(Error::Invalid(
                            "--refined-samples must be energy, blend or both",
                        ))
                    }
                };
                if copy_edge > 0 || tail.iter().any(|a| a == "--block-samples") {
                    return Err(Error::Invalid(
                        "--refined-samples is not available with block samples",
                    ));
                }
                vvf_container::coded::set_refined_samples(energy, blend);
            }
            // Research (VVF-IWC-001): block samples plus copy regions,
            // 16×16 (--copy-blocks; modes 5 and 6) or --copy-edge 8 (modes 7
            // and 8). Either implies --block-samples.
            vvf_container::coded::set_copy_edge(copy_edge);
            let key_interval = positive_limit(
                tail,
                "--key-interval",
                "--key-interval must be a positive frame count",
            )?
            .map(|n| u32::try_from(n).map_err(|_| Error::Invalid("--key-interval")))
            .transpose()?;
            if key_interval.is_some() && tail.iter().any(|a| a == "--tiled") {
                return Err(Error::Invalid(
                    "--key-interval applies to untiled encoding; tiled windows already bound seeks",
                ));
            }
            if tail.iter().any(|a| a == "--workers") && !tail.iter().any(|a| a == "--tiled") {
                return Err(Error::Invalid(
                    "--workers applies to tiled encoding, which compiles bricks in parallel",
                ));
            }
            let options = scene_options(tail)?;
            // VVF-BB P1: lossless plans reuse their timeline twins' plans.
            vvf_compiler::plan_reuse::set_enabled(!tail.iter().any(|a| a == "--no-plan-reuse"));
            vvf_compiler::plan_reuse::take_stats();
            if hdls_source::enabled(tail) && (args[1] == "-" || tail.iter().any(|a| a == "--tiled"))
            {
                return Err(Error::Invalid(
                    "--hdls-source requires a rereadable file and untiled encoding",
                ));
            }
            // One ledger across ingestion, compilation, selection and
            // verification (VVF-TD-003 Phase 2). Each stage's allocation cap is
            // what the ledger has left, and what a stage leaves resident is
            // reserved before the next stage runs.
            let ledger = Ledger::for_setting(memory_budget_setting(tail)?, limits);
            if tail.iter().any(|arg| arg == "--tiled") {
                return tiled::encode(
                    SourceInput::new(&args[1]),
                    output(tail)?,
                    &options,
                    tail,
                    &ledger,
                );
            }
            // Ingestion streams the source frame by frame; only the parsed
            // frames are resident (VVF-TD-003 Phase 1).
            let input = SourceInput::new(&args[1]);
            ledger.boundary("ingest");
            let mut ingest = ledger.reserve(STREAM_BUFFER_BYTES, "memory budget: source stream")?;
            let stream = input.open(&ledger.stage())?;
            let info = stream.info();
            let video_bytes = info
                .video_bytes()
                .ok_or(Error::Limit("source allocation"))?;
            let stream_bytes = info
                .stream_bytes()
                .ok_or(Error::Limit("source allocation"))?;
            ingest.grow(
                STREAM_BUFFER_BYTES + stream_bytes + video_bytes,
                "memory budget: source frames",
            )?;
            let (source, source_digest) = stream.into_video(&limits)?;
            ingest.set(video_bytes);
            ledger.boundary("compile");
            let phase_started = Instant::now();
            let (scene, field_only) = if retains_field_only(tail)? {
                let alternatives = compile_scene_alternatives(&source, &options, &ledger.stage())?;
                (alternatives.primary, alternatives.field_only)
            } else {
                (compile_scene(&source, &options, &ledger.stage())?, None)
            };
            phase_time("planning", phase_started);
            let primary_bytes = vvf_execution::scene_bytes(&scene)?;
            let field_only_bytes = field_only
                .as_ref()
                .map_or(Ok(0), vvf_execution::scene_bytes)?;
            let mut scenes =
                ledger.reserve(primary_bytes + field_only_bytes, "memory budget: scenes")?;
            // Selection and verification need the scene, not the source. A file
            // is re-read for verification, and a lossless stdin source is
            // checked by digest; only a lossy stdin source stays resident.
            // The default path's version 13 candidates (VVF-TD-004 Phase 5)
            // code a lossless source's samples directly, so it stays resident
            // through selection instead of being decoded again from the scene.
            let coding_source = requested_profile(tail)?.is_none()
                && options.pixels.max_error == 0
                && !tail
                    .iter()
                    .any(|arg| arg == "--zones" || arg == "--no-entropy-coding");
            let (resident, coding) = match input {
                SourceInput::Stdin if options.pixels.max_error > 0 => (Some(source), None),
                _ if coding_source => (None, Some(source)),
                _ => {
                    drop(source);
                    ingest.set(0);
                    (None, None)
                }
            };
            ledger.boundary("select");
            let phase_started = Instant::now();
            let bytes = encode_selected(
                &scene,
                field_only.as_ref(),
                coding.as_ref(),
                &options,
                tail,
                &ledger.stage(),
            )?;
            phase_time("candidate_selection", phase_started);
            if coding.is_some() {
                drop(coding);
                ingest.set(0);
            }
            let mut output_bytes =
                ledger.reserve(bytes.capacity(), "memory budget: encoded output")?;
            drop(field_only);
            scenes.set(primary_bytes);
            let bytes = if hdls_source::enabled(tail) {
                hdls_source::select(
                    input,
                    source_digest,
                    bytes,
                    &ledger,
                    options.pixels.max_work,
                    hdls_source::scopes(tail),
                )?
            } else {
                bytes
            };
            // A seek bound (VVF-TD-004 Phase 4): a samples file gains keys at
            // the interval as well as at cuts. Other files decode frames
            // directly once parsed, and are kept.
            let bytes = match key_interval {
                Some(interval)
                    if coded_mode(&bytes).is_some_and(vvf_container::coded::is_samples_mode) =>
                {
                    let _rekeyed =
                        ledger.reserve(bytes.capacity(), "memory budget: re-keyed output")?;
                    let policy = KeyPolicy {
                        cuts: true,
                        max_interval: Some(interval),
                    };
                    let rekeyed = rekey(&bytes, policy, &ledger.stage())?;
                    println!(
                        "key_interval={interval} applied=1 bytes_without_interval={}",
                        bytes.len()
                    );
                    rekeyed
                }
                Some(interval) => {
                    println!("key_interval={interval} applied=0 reason=not-a-samples-file");
                    bytes
                }
                None => bytes,
            };
            output_bytes.set(bytes.capacity());
            ledger.boundary("verify");
            let phase_started = Instant::now();
            // Verification holds one source frame (raw and parsed), the
            // digest's frame buffer and the stream's reader, then the decoder's
            // parse, then a window of decoded frames sized from what is left.
            let pixels = scene.field.width as usize * scene.field.height as usize;
            let frame_bytes = pixels * std::mem::size_of::<vvf_core::Rgb>();
            let _buffers = ledger.reserve(
                3 * frame_bytes + STREAM_BUFFER_BYTES,
                "memory budget: verification buffers",
            )?;
            let reference = match (input, &resident) {
                (_, Some(video)) => Reference::Resident(video),
                (SourceInput::File(_), None) => {
                    Reference::Stream(input.open(&ledger.stage())?, Some(source_digest))
                }
                (SourceInput::Stdin, None) => Reference::Digest(source_digest),
            };
            // The decoder's parse is bounded by the remaining headroom.
            let mut playback = Playback::open(&bytes, false, ledger.stage())?;
            let _decoder = ledger.reserve(playback.resident_bytes()?, "memory budget: decoder")?;
            let window_bytes = VERIFY_WINDOW_BYTES.min(ledger.available()).max(frame_bytes);
            let window = window_frames(pixels, window_bytes).min(scene.field.frame_count) as usize;
            let _window = ledger.reserve(
                window * (frame_bytes + std::mem::size_of::<Vec<vvf_core::Rgb>>()),
                "memory budget: verification window",
            )?;
            let verification = verify_windowed(&mut playback, reference, window_bytes)?;
            phase_time("verification", phase_started);
            drop(playback);
            if verification
                .quality
                .as_ref()
                .is_some_and(|quality| quality.max_error > options.pixels.max_error)
            {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            ledger.boundary("report");
            let phase_started = Instant::now();
            write(output(tail)?, &bytes)?;
            phase_time("encode_write", phase_started);
            report_scene(&scene, &bytes, Some(&options), &limits)?;
            ledger.boundary("end");
            println!(
                "verification={} windows={} window_frames={} source_sha256={} decoded_sha256={}",
                if verification.quality.is_some() {
                    "frames"
                } else {
                    "digest"
                },
                verification.windows,
                verification.window_frames,
                hex(&source_digest),
                hex(&verification.decoded_digest)
            );
            println!(
                "memory_budget={} ledger_peak_bytes={}",
                ledger.budget_label(),
                ledger.peak()
            );
        }
        "decode" => {
            validate_options(
                tail,
                &[
                    ("-o", true),
                    ("--cache-zones", false),
                    ("--decode-n", true),
                    ("--hdls-cache-bytes", true),
                    ("--max-work", true),
                    ("--max-output-bytes", true),
                    ("--window-frames", true),
                    ("--start", true),
                    ("--end", true),
                    ("--backend", true),
                    ("--workers", true),
                    ("--afro-device-fps", true),
                    ("--afro-prepared", false),
                    ("--no-afro", false),
                    ("--memory-envelope", true),
                    ("--host-reserve", true),
                    ("--dme-log", true),
                ],
            )?;
            let limits = compile_limits(tail, &limits)?;
            let control = decode_n_option(tail)?;
            if control.as_ref().is_some_and(|c| c.get() > 0)
                && (option(tail, "--hdls-cache-bytes").is_some()
                    || option(tail, "--backend").is_some()
                    || tail.iter().any(|a| a == "--cache-zones"))
            {
                return Err(Error::Invalid(
                    "--decode-n requires the native samples streaming path",
                ));
            }
            let requested = frame_range(tail)?;
            let envelope = tiled::envelope_settings(tail)?;
            if envelope.is_some() && !tiled::is_tiled_file(&args[1])? {
                return Err(Error::Invalid("--memory-envelope applies to tiled files"));
            }
            let decode_window = tiled::decode_window(&args[1], tail)?;
            let decode_workers = tiled::decode_workers(&args[1], tail)?;
            let afro = positive_limit(
                tail,
                "--afro-device-fps",
                "--afro-device-fps must be positive",
            )?
            .map(|fps| u32::try_from(fps).unwrap_or(u32::MAX));
            let afro_prepared = tail.iter().any(|arg| arg == "--afro-prepared");
            let no_afro = tail.iter().any(|arg| arg == "--no-afro");
            if no_afro && (afro_prepared || afro.is_some()) {
                return Err(Error::Invalid(
                    "--no-afro excludes --afro-prepared and --afro-device-fps",
                ));
            }
            if (afro.is_some() || afro_prepared)
                && (!tiled::is_tiled_file(&args[1])?
                    || option(tail, "--hdls-cache-bytes").is_some()
                    || tail.iter().any(|arg| arg == "--cache-zones"))
            {
                return Err(Error::Invalid(
                    "--afro-device-fps requires unpaged tiled decode",
                ));
            }
            if requested != (None, None) && tail.iter().any(|a| a == "--hdls-cache-bytes") {
                return Err(Error::Invalid(
                    "--start and --end apply to unpaged decoding",
                ));
            }
            if let Some(cache_bytes) = positive_limit(
                tail,
                "--hdls-cache-bytes",
                "--hdls-cache-bytes must be positive",
            )? {
                if option(tail, "--backend").is_some() {
                    return Err(Error::Invalid(
                        "--backend is not supported for paged decode",
                    ));
                }
                if tail.iter().any(|a| a == "--cache-zones") {
                    return Err(Error::Invalid("select one decode residency policy"));
                }
                return decode_paged(&args[1], output(tail)?, cache_bytes, &limits);
            }
            if tiled::is_tiled_file(&args[1])? {
                if option(tail, "--backend").is_some() {
                    return Err(Error::Invalid(
                        "--backend is not supported for tiled decode",
                    ));
                }
                let result = tiled::decode(
                    &args[1],
                    output(tail)?,
                    decode_window,
                    decode_workers,
                    if no_afro {
                        None
                    } else {
                        Some(afro.unwrap_or(vvf_execution::afro::GLOBAL_MAX_FPS))
                    },
                    requested,
                    envelope,
                    control.clone(),
                    &limits,
                );
                if result.is_ok() {
                    report_decode_n(control.as_ref());
                }
                return result;
            }
            let bytes = read(&args[1], &limits)?;
            if coded_mode(&bytes).is_some_and(vvf_container::coded::is_samples_mode)
                && !tail.iter().any(|a| a == "--cache-zones")
            {
                if option(tail, "--backend").is_some() {
                    return Err(Error::Invalid(
                        "--backend is not supported for coded-samples decode",
                    ));
                }
                // Version 13 samples stream frame by frame from the nearest
                // key, without expanding the file (VVF-TD-004 Phase 4).
                return decode_coded_samples(
                    &bytes,
                    requested,
                    output(tail)?,
                    control.as_ref(),
                    &limits,
                );
            }
            if control.as_ref().is_some_and(|c| c.get() > 0) {
                return Err(Error::Unsupported(
                    "--decode-n needs samples or tiled input",
                ));
            }
            let phase_started = Instant::now();
            let mut decoder =
                Playback::open(&bytes, tail.iter().any(|a| a == "--cache-zones"), limits)?;
            phase_time("parse", phase_started);
            let (start, end) = resolve_range(requested, decoder.frame_count())?;
            if output(tail)? == "-" {
                if let Playback::Standard(native) = &decoder {
                    stream_stdout(native, start, end)?;
                    decoder.report_cache("sequence", true);
                    return Ok(());
                }
            }
            #[cfg(feature = "acceleration")]
            if let Some(name) = option(tail, "--backend") {
                use vvf_accelerators::Backend;
                let backend = match name {
                    "scalar" => Backend::Scalar,
                    "packed" => Backend::Packed,
                    "gpu" => Backend::Gpu,
                    "auto" => Backend::Auto,
                    _ => return Err(Error::Invalid("--backend must be scalar|packed|gpu|auto")),
                };
                let native = match &decoder {
                    Playback::Standard(native) => native.clone(),
                    _ => {
                        return Err(Error::Invalid(
                            "--backend supports standard VVF scenes only",
                        ))
                    }
                };
                let accelerators = vvf_accelerators::Accelerators::new(backend)
                    .map_err(|e| Error::Io(e.to_string()))?;
                let programme = native.programme();
                let frame_pixels = (programme.width as usize)
                    .checked_mul(programme.height as usize)
                    .ok_or(Error::Limit("decode output size"))?;
                let output_bytes = frame_pixels
                    .checked_mul(3)
                    .and_then(|n| n.checked_mul((end - start) as usize))
                    .and_then(|n| n.checked_add(24))
                    .ok_or(Error::Limit("decode output size"))?;
                if output_bytes > limits.max_file_bytes {
                    return Err(Error::Limit("decode output bytes"));
                }
                if frame_pixels
                    .checked_mul((end - start) as usize)
                    .map_or(true, |samples| samples > limits.max_work)
                {
                    return Err(Error::Limit("decode work"));
                }
                let file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(output(tail)?)
                    .map_err(io_error)?;
                let mut writer = std::io::BufWriter::new(file);
                writer.write_all(b"RGBV").map_err(io_error)?;
                for n in [
                    programme.width,
                    programme.height,
                    programme.timebase_num,
                    programme.timebase_den,
                    end - start,
                ] {
                    writer.write_all(&n.to_le_bytes()).map_err(io_error)?;
                }
                let mut accelerated_samples = 0usize;
                let mut frames_without_acceleration = 0u32;
                let mut resolved_backend = vvf_accelerators::Backend::Scalar;
                for tick in start..end {
                    let frame =
                        native.decode_frame_with_accelerators(tick, backend, &accelerators)?;
                    accelerated_samples =
                        accelerated_samples.saturating_add(frame.accelerated_samples);
                    if frame.accelerated_samples > 0 {
                        resolved_backend = frame.resolved_backend;
                    }
                    if frame.accelerated_samples == 0 {
                        frames_without_acceleration += 1;
                    }
                    for pixel in frame.pixels {
                        writer.write_all(&pixel).map_err(io_error)?;
                    }
                }
                writer.flush().map_err(io_error)?;
                let capability = (accelerated_samples > 0)
                    .then(|| accelerators.capabilities().into_iter().next())
                    .flatten();
                println!("requested_backend={name} resolved_backend={resolved_backend:?} device={} software={} accelerated_samples={} frames_without_acceleration={} frames={}",
                    capability.as_ref().map_or("no eligible samples", |c| c.device.as_str()),
                    capability.as_ref().map_or_else(|| "n/a".to_owned(), |c| c.software.to_string()),
                    accelerated_samples, frames_without_acceleration, end-start);
                return Ok(());
            }
            #[cfg(not(feature = "acceleration"))]
            if option(tail, "--backend").is_some() {
                return Err(Error::Invalid(
                    "--backend requires the acceleration build feature",
                ));
            }
            #[cfg(feature = "mesut")]
            let count = end - start;
            #[cfg(feature = "mesut")]
            if let Playback::Standard(native) = &decoder {
                if env::var_os("VVF_PHASE_TIMING").is_none() {
                    let programme = native.programme();
                    let size = (programme.width as usize)
                        .checked_mul(programme.height as usize)
                        .and_then(|n| n.checked_mul(count as usize))
                        .and_then(|n| n.checked_mul(3))
                        .and_then(|n| n.checked_add(24))
                        .ok_or(Error::Limit("source bytes"))?;
                    if size > limits.max_file_bytes {
                        return Err(Error::Limit("source bytes"));
                    }
                    let mut writer = std::io::BufWriter::new(decode_output(output(tail)?)?);
                    writer.write_all(b"RGBV").map_err(io_error)?;
                    for n in [
                        programme.width,
                        programme.height,
                        programme.timebase_num,
                        programme.timebase_den,
                        count,
                    ] {
                        writer.write_all(&n.to_le_bytes()).map_err(io_error)?;
                    }
                    native
                        .decode_sequence_to_writer(start, end, writer)?
                        .flush()
                        .map_err(io_error)?;
                    return Ok(());
                }
            }
            let phase_started = Instant::now();
            let video = decoder.decode_sequence(start, end)?;
            phase_time("reconstruction", phase_started);
            let phase_started = Instant::now();
            let encoded = source_encode(&video, &limits)?;
            phase_time("rgbv_serialization", phase_started);
            let phase_started = Instant::now();
            let mut out = decode_output(output(tail)?)?;
            out.write_all(&encoded)
                .and_then(|()| out.flush())
                .map_err(io_error)?;
            phase_time("decode_write", phase_started);
            decoder.report_cache("sequence", output(tail)? == "-");
        }
        "play" => return play::run(&args[1], tail, &limits),
        "transcode" => return transcode::run(&args[1], tail),
        "inspect" | "verify" => {
            validate_options(
                tail,
                &[
                    ("--gates", false),
                    ("--structure", false),
                    ("--functions", false),
                    ("--motion", false),
                    ("--conformance", false),
                    ("--source", true),
                    ("--max-error", true),
                    ("--max-work", true),
                    ("--max-output-bytes", true),
                    ("--window-frames", true),
                    ("--workers", true),
                ],
            )?;
            let limits = compile_limits(tail, &limits)?;
            if is_source(&args[1])? {
                refuse_structure(tail)?;
                if tail.iter().any(|a| a == "--window-frames") {
                    return Err(Error::Invalid("--window-frames applies to tiled files"));
                }
                if tail.iter().any(|a| a == "--workers") {
                    return Err(Error::Invalid("--workers applies to tiled files"));
                }
                return report_source(SourceInput::new(&args[1]), &limits);
            }
            let source = tail
                .windows(2)
                .find(|pair| pair[0] == "--source")
                .map(|pair| pair[1].as_str());
            if args[0] == "inspect" && (source.is_some() || tail.iter().any(|a| a == "--max-error"))
            {
                return Err(Error::Invalid("--source and --max-error apply to verify"));
            }
            let decode_window = tiled::decode_window(&args[1], tail)?;
            let decode_workers = tiled::decode_workers(&args[1], tail)?;
            if tiled::is_tiled_file(&args[1])? {
                refuse_structure(tail)?;
                return tiled::inspect_or_verify(
                    &args[1],
                    args[0] == "verify",
                    source.map(SourceInput::new),
                    error_bound(tail)?,
                    decode_window,
                    decode_workers,
                    &limits,
                );
            }
            let bytes = read(&args[1], &limits)?;
            if let Some(source) = source {
                // Container against source, one window of frames at a time.
                let max_error = error_bound(tail)?;
                let stream = SourceInput::new(source).open(&limits)?;
                let mut playback = Playback::open(&bytes, false, limits)?;
                let verification = verify_windowed(
                    &mut playback,
                    Reference::Stream(stream, None),
                    VERIFY_WINDOW_BYTES,
                )?;
                let quality = verification
                    .quality
                    .ok_or(Error::Invalid("verification quality"))?;
                println!(
                    "frames={} windows={} window_frames={} max_error={} mse={} psnr={} source_sha256={} decoded_sha256={}",
                    playback.frame_count(),
                    verification.windows,
                    verification.window_frames,
                    quality.max_error,
                    quality.mse,
                    quality.psnr,
                    verification.source_digest.as_ref().map_or_else(String::new, hex),
                    hex(&verification.decoded_digest)
                );
                if quality.max_error > max_error {
                    return Err(Error::Invalid("reconstruction exceeds --max-error"));
                }
                println!("valid: reconstruction within max_error={max_error} of the source");
                refuse_structure(tail)?;
                return Ok(());
            }
            if bytes.get(4..6) == Some(&ZONED_VERSION.to_le_bytes()) {
                refuse_structure(tail)?;
                let tree = parse_zone_tree(&bytes, &limits)?;
                report_zone_tree(&tree, bytes.len())?;
                if args[0] == "verify" {
                    let count = tree.frame_count;
                    let decoder = vvf_decoder::zoned::ZonedDecoder::new(tree, limits)?;
                    decode_in_windows(count, |start, end| decoder.decode_sequence(start, end))?;
                    println!("valid experimental zone tree; all frames reconstructed");
                }
                return Ok(());
            }
            if bytes.get(4..6) == Some(&11u16.to_le_bytes()) {
                refuse_structure(tail)?;
                let scene = parse_cidm(&bytes, &limits)?;
                report_cidm(&scene, bytes.len())?;
                if args[0] == "verify" {
                    let count = scene.cameras.len() as u32;
                    let decoder = CidmDecoder::new(scene, limits)?;
                    for tick in 0..count {
                        decoder.decode_frame(tick)?;
                    }
                    println!("valid experimental CIDM scene; all frames reconstructed");
                }
                return Ok(());
            }
            if is_scoped(&bytes) {
                refuse_structure(tail)?;
                let scoped = parse_scoped(&bytes, &limits)?;
                report_scoped(&scoped, bytes.len())?;
                if args[0] == "verify" {
                    let count = scoped.field.frame_count;
                    let decoder = ScopedDecoder::new(scoped, limits)?;
                    for tick in 0..count {
                        decoder.decode_frame(tick)?;
                    }
                    println!("valid experimental scoped hybrid field; all frames reconstructed");
                }
                return Ok(());
            }
            if bytes.get(4..6) == Some(&10u16.to_le_bytes()) {
                refuse_structure(tail)?;
                let field = parse_hybrid(&bytes, &limits)?;
                report_hybrid(&field, bytes.len())?;
                if args[0] == "verify" {
                    let count = field.frame_count;
                    let decoder = HybridDecoder::new(field, limits)?;
                    // Verification releases each output frame before the next.
                    for tick in 0..count {
                        decoder.decode_frame(tick)?;
                    }
                    println!("valid experimental hybrid field; all frames reconstructed");
                }
                return Ok(());
            }
            if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
                refuse_structure(tail)?;
                let video = parse_property_video(&bytes, &limits)?;
                if args[0] == "verify" {
                    let count = video.frame_count;
                    let decoder = PropertyDecoder::new(video, limits)?;
                    decode_in_windows(count, |start, end| decoder.decode_sequence(start, end))?;
                    println!("valid experimental property video; all frames reconstructed");
                    report_properties(decoder.video(), bytes.len())?;
                } else {
                    report_properties(&video, bytes.len())?;
                }
                return Ok(());
            }
            if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
                refuse_structure(tail)?;
                let scene = parse_temporal_scene(&bytes, &limits)?;
                if args[0] == "verify" {
                    let count = scene.base.field.frame_count;
                    let decoder = TemporalDecoder::new(scene, limits)?;
                    decode_in_windows(count, |start, end| decoder.decode_sequence(start, end))?;
                    println!("valid experimental temporal scene; all frames reconstructed");
                } else {
                    report(&scene.base.field, bytes.len());
                }
                return report_temporal(&bytes, &limits);
            }
            let p = parse_scene(&bytes, &limits)?;
            if args[0] == "verify" {
                let count = p.field.frame_count;
                let decoder = Decoder::new_scene(p, limits)?;
                decode_in_windows(count, |start, end| decoder.decode_sequence(start, end))?;
                println!("valid experimental reference; all frames reconstructed");
                report_scene(decoder.scene(), &bytes, None, &limits)?;
                if structure_requested(tail) {
                    report_structure(decoder.scene(), &bytes, &limits)?;
                }
            } else {
                report_scene(&p, &bytes, None, &limits)?;
                if structure_requested(tail) {
                    report_structure(&p, &bytes, &limits)?;
                }
            }
        }
        "benchmark" => {
            validate_options(
                tail,
                &[
                    ("--max-error", true),
                    ("--max-work", true),
                    ("--max-output-bytes", true),
                    ("--profile", true),
                    ("--animation", false),
                    ("--cache-zones", false),
                    ("--no-shared-functions", false),
                    ("--no-subspacing", false),
                    ("--no-regions", false),
                    ("--no-curve-fitting", false),
                    ("--no-gain-curves", false),
                    ("--no-regional-gain", false),
                    ("--no-motion", false),
                    ("--zones", false),
                    ("--zone-tree", false),
                    ("--no-property-video", false),
                    ("--no-temporal-breaks", false),
                    ("--no-hdls", false),
                    ("--no-hdls-scopes", false),
                    ("--no-entropy-coding", false),
                    ("--no-dcss", false),
                    ("--no-null-classing", false),
                    ("--piecewise", false),
                    ("--max-break-diff-depth", true),
                ],
            )?;
            let limits = compile_limits(tail, &limits)?;
            let source = read_source(&args[1], &limits)?;
            let options = scene_options(tail)?;
            let start = Instant::now();
            let (scene, field_only) = if retains_field_only(tail)? {
                let alternatives = compile_scene_alternatives(&source, &options, &limits)?;
                (alternatives.primary, alternatives.field_only)
            } else {
                (compile_scene(&source, &options, &limits)?, None)
            };
            let reconstruction = (options.pixels.max_error == 0).then_some(&source);
            let bytes = encode_selected(
                &scene,
                field_only.as_ref(),
                reconstruction,
                &options,
                tail,
                &limits,
            )?;
            let encode_ns = start.elapsed().as_nanos();
            let start = Instant::now();
            let mut decoder =
                Playback::open(&bytes, tail.iter().any(|a| a == "--cache-zones"), limits)?;
            let decoded = decoder.decode_sequence(0, scene.field.frame_count)?;
            let decode_ns = start.elapsed().as_nanos();
            decoder.report_cache("sequence", false);
            let start = Instant::now();
            decoder.decode_frame(scene.field.frame_count - 1)?;
            let seek_ns = start.elapsed().as_nanos();
            decoder.report_cache("seek", false);
            let q = quality(&source.frames, &decoded.frames)?;
            if q.max_error > options.pixels.max_error {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            report_scene(&scene, &bytes, Some(&options), &limits)?;
            println!("source_rgb_bytes={} encode_ns={} decode_ns={} seek_ns={} max_error={} mse={} psnr={}",source.frames.len()*source.width as usize*source.height as usize*3,encode_ns,decode_ns,seek_ns,q.max_error,q.mse,q.psnr);
        }
        _ => return Err(Error::Unsupported("command")),
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vvf: {e}");
            if let Some(name) = env::args().next() {
                eprintln!(
                    "Use {} --help for the experimental interface.",
                    Path::new(&name).display()
                );
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod memory_budget_tests {
    use super::*;

    #[test]
    fn a_dynamic_ceiling_is_held_bytes_plus_half_the_free_within_the_range() {
        assert_eq!(dynamic_limit(0, 0), MIN_MEMORY_BUDGET);
        assert_eq!(dynamic_limit(256 << 20, 2 << 30), (256 << 20) + (1 << 30));
        assert_eq!(dynamic_limit(1 << 30, 64 << 30), MAX_MEMORY_BUDGET);
        assert_eq!(dynamic_limit(usize::MAX, usize::MAX), MAX_MEMORY_BUDGET);
    }

    #[test]
    fn a_dynamic_ledger_starts_in_range_and_its_sampler_stops_with_it() {
        let ledger = Ledger::for_setting(MemoryBudgetSetting::Dynamic, Limits::default());
        assert_eq!(ledger.declared(), Some(MIN_MEMORY_BUDGET));
        let limit = ledger.budget.limit();
        assert!((MIN_MEMORY_BUDGET..=MAX_MEMORY_BUDGET).contains(&limit));
        let held = ledger.reserve(MIN_MEMORY_BUDGET, "test").unwrap();
        assert!(ledger
            .budget_label()
            .starts_with("dynamic memory_limit_low="));
        drop(held);
        // Dropping the ledger joins the sampler thread.
        drop(ledger);
    }

    #[test]
    fn the_default_budget_is_one_gib() {
        assert_eq!(
            memory_budget_setting(&[]).unwrap(),
            MemoryBudgetSetting::Fixed(DEFAULT_MEMORY_BUDGET)
        );
        let dynamic = ["--memory-budget".to_string(), "dynamic".to_string()];
        let dynamic = memory_budget_setting(&dynamic).unwrap();
        assert_eq!(dynamic, MemoryBudgetSetting::Dynamic);
        assert_eq!(dynamic.planning_bytes(), MIN_MEMORY_BUDGET);
    }
}

#[cfg(test)]
mod structure_census_tests {
    use super::*;
    use vvf_core::{Gate, MotionCache};

    fn constant(start: u32, end: u32) -> Gate {
        Gate {
            start,
            end,
            reference: [1, 2, 3],
            kind: GateKind::Constant,
        }
    }

    fn raw(start: u32, end: u32) -> Gate {
        let samples = vec![[9, 9, 9]; (end - start) as usize];
        Gate {
            start,
            end,
            reference: [0, 0, 0],
            kind: GateKind::Raw { samples },
        }
    }

    fn linear(start: u32, end: u32) -> Gate {
        Gate {
            start,
            end,
            reference: [0, 0, 0],
            kind: GateKind::Linear { end: [4, 5, 6] },
        }
    }

    fn piecewise(start: u32, end: u32) -> Gate {
        Gate {
            start,
            end,
            reference: [0, 0, 0],
            kind: GateKind::PiecewiseLinear {
                knots: vec![(start, [7, 7, 7])],
            },
        }
    }

    fn field(width: u32, height: u32, frames: u32, pixels: Vec<Vec<Gate>>) -> Scene {
        Scene {
            field: Programme {
                width,
                height,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: frames,
                pixels,
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        }
    }

    #[test]
    fn row_runs_follow_shared_schedules_and_stop_at_the_row_end() {
        let scene = field(
            4,
            1,
            4,
            vec![
                vec![constant(0, 4)],
                vec![constant(0, 4)],
                vec![raw(0, 4)],
                vec![constant(0, 2), constant(2, 4)],
            ],
        );
        let census = structure_census(&scene).unwrap();
        assert_eq!(census.constant_row_runs, 2);
        assert_eq!(census.constant_row_pixels, 3);
        assert_eq!(census.constant_row_runs_ge16, 0);
        assert_eq!(census.constant_longest_run, 2);
        assert_eq!(census.constant_gates, 4);
        assert_eq!(census.constant_pixel_ticks, 12);
        assert_eq!(census.constant_full_gates, 2);
        assert_eq!(census.constant_adjacent_same, 1);
        assert_eq!(census.constant_adjacent_step, 0);
        assert_eq!(census.raw_row_runs, 1);
        assert_eq!(census.raw_row_pixels, 1);
        assert_eq!(census.raw_gates, 1);
        assert_eq!(census.raw_pixel_ticks, 4);
        assert_eq!(census.raw_full_gates, 1);
        assert_eq!(census.piecewise_gates, 0);
        assert_eq!(census.motion_caches, 0);

        let stacked = field(
            2,
            2,
            4,
            vec![
                vec![raw(0, 4)],
                vec![raw(0, 4)],
                vec![raw(0, 4)],
                vec![raw(0, 4)],
            ],
        );
        let stacked = structure_census(&stacked).unwrap();
        assert_eq!(stacked.raw_row_runs, 2);
        assert_eq!(stacked.raw_row_pixels, 4);
        assert_eq!(stacked.raw_longest_run, 2);
        assert_eq!(stacked.constant_row_runs, 0);

        let split = field(
            2,
            1,
            4,
            vec![vec![raw(0, 4)], vec![constant(0, 2), raw(2, 4)]],
        );
        let split = structure_census(&split).unwrap();
        assert_eq!(split.raw_row_runs, 2);
        assert_eq!(split.raw_row_pixels, 2);
        assert_eq!(split.constant_row_runs, 0);
        assert_eq!(split.constant_gates, 1);

        let mut step = field(1, 1, 4, vec![vec![constant(0, 2), constant(2, 4)]]);
        step.field.pixels[0][1].reference = [8, 8, 8];
        let step = structure_census(&step).unwrap();
        assert_eq!(step.constant_adjacent_same, 0);
        assert_eq!(step.constant_adjacent_step, 1);
        assert_eq!(step.constant_gates, 2);
    }

    #[test]
    fn a_header_length_run_is_counted_and_other_kinds_stay_out_of_the_runs() {
        let wide = field(16, 1, 2, vec![vec![constant(0, 2)]; 16]);
        let wide = structure_census(&wide).unwrap();
        assert_eq!(wide.constant_row_runs, 1);
        assert_eq!(wide.constant_row_runs_ge16, 1);
        assert_eq!(wide.constant_row_pixels, 16);

        let other = field(
            3,
            1,
            2,
            vec![
                vec![linear(0, 2)],
                vec![piecewise(0, 2)],
                vec![constant(0, 2)],
            ],
        );
        let other = structure_census(&other).unwrap();
        assert_eq!(other.constant_row_runs, 1);
        assert_eq!(other.constant_row_pixels, 1);
        assert_eq!(other.raw_row_runs, 0);
        assert_eq!(other.piecewise_gates, 1);
        assert_eq!(other.constant_gates, 1);

        let mut with_motion = field(1, 1, 2, vec![vec![constant(0, 2)]]);
        with_motion.motion.push(MotionCache {
            cache_id: 0,
            width: 1,
            height: 1,
            pixels: vec![[0, 0, 0]],
            mask: vec![true],
            start_tick: 0,
            end_tick: 1,
            positions: vec![(0, 0)],
            priority: 0,
        });
        assert_eq!(structure_census(&with_motion).unwrap().motion_caches, 1);
    }

    #[test]
    fn key_intervals_are_the_stored_index_only() {
        assert_eq!(key_interval_export(None, 64).unwrap(), ("absent", 0));
        assert_eq!(key_interval_export(Some(&[]), 64).unwrap(), ("present", 0));
        assert_eq!(
            key_interval_export(Some(&[0, 32]), 64).unwrap(),
            ("present", 2)
        );
        assert!(key_interval_export(Some(&[32, 0]), 64).is_err());
        assert!(key_interval_export(Some(&[64]), 64).is_err());
    }
}
