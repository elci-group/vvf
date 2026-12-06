//! Bounded native VVFA decoding and PipeWire playback, isolated from the UI.
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use vvf_container::audio::{self, seek::IndexedDecoder, stream::Header, Format};

pub type Result<T> = std::result::Result<T, String>;
const INDEX_BYTES: usize = 16 * 1024 * 1024;
const CHUNK_MS: u64 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scale {
    #[default]
    Auto,
    Bits16,
    Bits24,
    Bits32,
}
impl Scale {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Bits16,
            Self::Bits16 => Self::Bits24,
            Self::Bits24 => Self::Bits32,
            Self::Bits32 => Self::Auto,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "PCM scale: Auto",
            Self::Bits16 => "PCM scale: 16-bit",
            Self::Bits24 => "PCM scale: 24-bit",
            Self::Bits32 => "PCM scale: 32-bit",
        }
    }
    fn divisor(self, detected: f32) -> f32 {
        match self {
            Self::Auto => detected,
            Self::Bits16 => 32768.,
            Self::Bits24 => 8388608.,
            Self::Bits32 => 2147483648.,
        }
    }
    /// Divisor actually used for output. An explicit override never divides
    /// below what the track's decoded range needs, so choosing a wider scale
    /// than the data uses sounds identical to Auto instead of inaudible;
    /// choosing a narrower one still clips loudly (that is the override).
    pub fn effective_divisor(self, detected: f32, peak: u64) -> f32 {
        let chosen = self.divisor(detected);
        if matches!(self, Self::Auto) || peak == 0 {
            return chosen;
        }
        chosen.min(smallest_divisor(peak))
    }
}

pub struct Track {
    decoder: IndexedDecoder<BufReader<File>>,
    pub header: Header,
    cached: Option<(usize, Vec<i32>)>,
    pub detected: f32,
    /// Largest absolute sample decoded so far; basis for scale advisories.
    pub peak: u64,
}
impl Track {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let decoder = IndexedDecoder::open(
            BufReader::new(File::open(path).map_err(|e| e.to_string())?),
            audio::Limits {
                max_bytes: 2 * 1024 * 1024 * 1024,
                max_samples: usize::MAX / 16,
            },
            INDEX_BYTES,
        )
        .map_err(str::to_string)?;
        let header = decoder.header();
        if header.frames == 0
            || !(8000..=384000).contains(&header.rate)
            || !(1..=8).contains(&header.channels)
        {
            return Err("Playback supports nonempty 8–384 kHz audio with 1–8 channels".into());
        }
        let mut track = Self {
            decoder,
            header,
            cached: None,
            detected: 32768.,
            peak: 0,
        };
        if header.format == Format::I32 {
            // Full scan: Auto keeps its quick prefix heuristic, but the
            // global peak lets explicit scale overrides clamp to the data
            // instead of going silent or clipping later in the track.
            let prefix_end = u64::from(header.rate / 4).min(header.frames);
            let mut prefix_peak = 0u64;
            let mut at = 0u64;
            while at < header.frames {
                let count = 65536u32.min((header.frames - at) as u32);
                let chunk = track.frames(at, count)?;
                let chunk_peak = chunk
                    .iter()
                    .map(|s| i64::from(*s).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                track.peak = track.peak.max(chunk_peak);
                if at < prefix_end {
                    prefix_peak = prefix_peak.max(chunk_peak);
                }
                at += u64::from(count);
            }
            track.detected = smallest_divisor(prefix_peak);
        }
        Ok(track)
    }

    /// Reuse the decoded source block across output chunks and nearby seeks.
    pub fn frames(&mut self, first: u64, count: u32) -> Result<Vec<i32>> {
        let end = first.checked_add(u64::from(count)).ok_or("Seek overflow")?;
        if end > self.header.frames {
            return Err("Seek is outside the track".into());
        }
        let channels = usize::from(self.header.channels);
        let mut out = Vec::with_capacity(count as usize * channels);
        let mut at = first;
        while at < end {
            let index = self
                .decoder
                .entries()
                .partition_point(|e| e.first_frame + u64::from(e.frames) <= at);
            let entry = *self
                .decoder
                .entries()
                .get(index)
                .ok_or("Missing audio block")?;
            if self.cached.as_ref().map(|c| c.0) != Some(index) {
                self.cached = Some((
                    index,
                    self.decoder
                        .read_block(index)
                        .map_err(str::to_string)?
                        .samples,
                ));
            }
            let stop = end.min(entry.first_frame + u64::from(entry.frames));
            let offset = (at - entry.first_frame) as usize * channels;
            let length = (stop - at) as usize * channels;
            let samples =
                &self.cached.as_ref().ok_or("Missing decoded samples")?.1[offset..offset + length];
            for sample in samples {
                self.peak = self.peak.max(i64::from(*sample).unsigned_abs());
            }
            out.extend_from_slice(samples);
            at = stop;
        }
        Ok(out)
    }
}

/// Smallest presentation divisor that maps `peak` to at most full scale.
fn smallest_divisor(peak: u64) -> f32 {
    if peak <= 32768 {
        32768.
    } else if peak <= 8388608 {
        8388608.
    } else {
        2147483648.
    }
}

/// Number of visualiser bars; log-spaced from 40 Hz to 16 kHz.
pub const VIS_BANDS: usize = 24;
const VIS_FFT: usize = 1024;
/// Level gain: a full-scale sine lands around 0.7 in its band.
const VIS_GAIN: f32 = 3.0;
/// Per-chunk decay of previously seen levels (fast attack, smooth fall).
const VIS_DECAY: f32 = 0.75;

/// In-place iterative radix-2 FFT. `real.len()` must be a power of two.
fn fft_inplace(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            real.swap(i, j);
            imag.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                // sin_cos returns (sin, cos); the twiddle is cos + i·sin.
                let (sin, cos) = (ang * k as f32).sin_cos();
                let (wr, wi) = (cos, sin);
                let a = start + k;
                let b = a + len / 2;
                let (xr, xi) = (real[b], imag[b]);
                let tr = xr * wr - xi * wi;
                let ti = xr * wi + xi * wr;
                real[b] = real[a] - tr;
                imag[b] = imag[a] - ti;
                real[a] += tr;
                imag[a] += ti;
            }
        }
        len *= 2;
    }
}

/// Hann-windowed spectrum over the mono mixdown, folded into `bands` with
/// fast attack and per-chunk decay. Float-bit-pattern sources are read as
/// floats; integer sources are scaled by 1/32768 before windowing.
pub fn vis_levels(
    samples: &[i32],
    channels: usize,
    rate: u32,
    format: Format,
    vis: &mut [f32; VIS_BANDS],
) {
    let channels = channels.max(1);
    let frames = VIS_FFT.min(samples.len() / channels);
    let mut real = vec![0f32; VIS_FFT];
    let mut imag = vec![0f32; VIS_FFT];
    for i in 0..frames {
        let mut acc = 0f64;
        for channel in 0..channels {
            let s = &samples[i * channels + channel];
            acc += match format {
                Format::I32 => f64::from(*s) / 32768.,
                Format::F32Bits => f64::from(f32::from_bits(*s as u32)),
            };
        }
        let t = f64::from(i as u32) / f64::from(VIS_FFT as u32);
        real[i] =
            (acc / channels as f64) as f32 * (0.5 - 0.5 * (std::f64::consts::TAU * t).cos()) as f32;
    }
    fft_inplace(&mut real, &mut imag);
    let nyquist = rate as f32 / 2.;
    let (lo, hi) = (40f32, 16000f32.min(nyquist));
    let ratio = (hi / lo).ln() / VIS_BANDS as f32;
    for (b, level) in vis.iter_mut().enumerate() {
        let f0 = lo * (ratio * b as f32).exp();
        let f1 = lo * (ratio * (b + 1) as f32).exp();
        let bin = |f: f32| ((f / nyquist) * (VIS_FFT / 2) as f32).round() as usize;
        let bin0 = bin(f0).max(1);
        let bin1 = bin(f1).clamp(bin0 + 1, VIS_FFT / 2);
        let mut power = 0f32;
        for r in &real[bin0..bin1] {
            power += r * r;
        }
        for r in &imag[bin0..bin1] {
            power += r * r;
        }
        let amp = (power / (bin1 - bin0) as f32).sqrt();
        // Normalise the coherent-gain of the Hann window (N/4) so a
        // full-scale sine lands near 1 before the headroom gain.
        let amp = amp * (4. / VIS_FFT as f32);
        *level = (*level * VIS_DECAY).max((amp * VIS_GAIN).clamp(0., 1.));
    }
}
fn range_name(peak: u64) -> &'static str {
    if peak <= 32768 {
        "16-bit"
    } else if peak <= 8388608 {
        "24-bit"
    } else {
        "32-bit"
    }
}
/// Warn when a chosen scale divides far below the track's decoded range;
/// the output divisor is clamped, so this is informational, not an error.
fn scale_advisory(track: &Track, scale: Scale) -> Option<String> {
    if track.header.format != Format::I32 || track.peak == 0 {
        return None;
    }
    let required = smallest_divisor(track.peak);
    let chosen = scale.divisor(track.detected);
    if chosen > required {
        let range = range_name(track.peak);
        return Some(format!(
            "{} clamped to {}: decoded samples peak at {} ({range} range), so the wider divisor would be inaudible. Output matches Auto.",
            scale.label(),
            range,
            track.peak
        ));
    }
    None
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub serial: u64,
    pub title: String,
    pub message: String,
    pub error: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub header: Option<Header>,
    pub path: Option<PathBuf>,
    pub position: u64,
    pub playing: bool,
    pub loading: bool,
    pub ended: u64,
    pub notice: Option<Notice>,
    /// Smoothed visualiser band levels, 0..1, log-spaced 40 Hz..16 kHz.
    pub vis: [f32; VIS_BANDS],
}
pub enum Command {
    Open(PathBuf, bool),
    Play,
    Pause,
    Stop,
    Seek(u64),
    Volume(f32),
    Scale(Scale),
}
type ProcessSlot = Arc<Mutex<Option<Child>>>;
fn terminate(slot: &ProcessSlot) {
    if let Some(mut child) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct Sink {
    input: Option<ChildStdin>,
    process: ProcessSlot,
}
impl Sink {
    fn open(rate: u32, slot: ProcessSlot) -> Result<Self> {
        let mut child = Process::new("pw-cat")
            .args([
                "--playback",
                "--raw",
                "--format",
                "f32",
                "--channels",
                "2",
                "--rate",
                &rate.to_string(),
                "--latency",
                "80ms",
                "--properties",
                "{ application.name = \"VVFA Audio\" node.name = \"vvfa-player\" media.name = \"VVFA playback\" }",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start PipeWire output: {e}"))?;
        let input = child.stdin.take().ok_or("Missing audio output pipe")?;
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        Ok(Self {
            input: Some(input),
            process: slot,
        })
    }
    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.input
            .as_mut()
            .ok_or("Audio output closed")?
            .write_all(data)
            .map_err(|e| format!("Audio output disconnected: {e}"))
    }
    fn drain(&mut self, quit: &AtomicBool, interrupted: &AtomicBool) -> Result<()> {
        self.input.take();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline
            && !quit.load(Ordering::Acquire)
            && !interrupted.load(Ordering::Acquire)
        {
            let finished = self
                .process
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
                .map(|c| c.try_wait())
                .transpose()
                .map_err(|e| e.to_string())?
                .flatten();
            if let Some(status) = finished {
                return if status.success() {
                    Ok(())
                } else {
                    Err("Audio device rejected playback".into())
                };
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        terminate(&self.process);
    }
}

pub struct Engine {
    tx: SyncSender<Command>,
    state: Arc<Mutex<Snapshot>>,
    quit: Arc<AtomicBool>,
    interrupted: Arc<AtomicBool>,
    process: ProcessSlot,
    thread: Option<JoinHandle<()>>,
}
impl Engine {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel(32);
        let state = Arc::new(Mutex::new(Snapshot::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let interrupted = Arc::new(AtomicBool::new(false));
        let process = Arc::new(Mutex::new(None));
        let (s, q, i, p) = (
            state.clone(),
            quit.clone(),
            interrupted.clone(),
            process.clone(),
        );
        let thread = thread::spawn(move || worker(rx, s, q, i, p));
        Self {
            tx,
            state,
            quit,
            interrupted,
            process,
            thread: Some(thread),
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn send(&self, command: Command) -> Result<()> {
        let flush = matches!(
            command,
            Command::Open(..) | Command::Pause | Command::Stop | Command::Seek(_)
        );
        if flush {
            self.interrupted.store(true, Ordering::Release);
            terminate(&self.process);
        }
        if self.tx.try_send(command).is_err() {
            self.interrupted.store(false, Ordering::Release);
            return Err("Playback is busy; try the control again".into());
        }
        Ok(())
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        terminate(&self.process);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn announce(state: &mut Snapshot, title: &str, message: String, error: bool) {
    if error {
        eprintln!("vvfa-player: {title}: {message}");
    }
    let serial = state.notice.as_ref().map_or(1, |n| n.serial + 1);
    state.notice = Some(Notice {
        serial,
        title: title.into(),
        message,
        error,
    });
}

/// Float presentation is separate from the exact integer/bit-pattern decoder.
/// VVFA I32 has no source bit-depth field; Auto uses a prefix-based scale and
/// explicit overrides are clamped to the track's decoded range. Non-finite
/// floats are silenced; output is bounded.
pub fn stereo(samples: &[i32], header: Header, divisor: f32, gain: f32) -> (Vec<u8>, bool) {
    let mut bytes = Vec::with_capacity(samples.len() / usize::from(header.channels) * 8);
    let mut altered = false;
    for frame in samples.chunks_exact(usize::from(header.channels)) {
        let mut values = [0f32; 8];
        for (i, sample) in frame.iter().enumerate() {
            let value = match header.format {
                Format::I32 => *sample as f32 / divisor,
                Format::F32Bits => f32::from_bits(*sample as u32),
            };
            values[i] = if value.is_finite() {
                value
            } else {
                altered = true;
                0.
            };
        }
        let (mut left, mut right) = if frame.len() == 1 {
            (values[0], values[0])
        } else {
            (values[0], values[1])
        };
        if frame.len() > 2 {
            left += values[2] * 0.707;
            right += values[2] * 0.707;
        }
        if frame.len() > 3 {
            left += values[3] * 0.25;
            right += values[3] * 0.25;
        }
        for (i, value) in values.iter().enumerate().take(frame.len()).skip(4) {
            if i % 2 == 0 {
                left += value * 0.5;
            } else {
                right += value * 0.5;
            }
        }
        for value in [left * gain, right * gain] {
            if value.abs() > 1. {
                altered = true;
            }
            bytes.extend(value.clamp(-1., 1.).to_le_bytes());
        }
    }
    (bytes, altered)
}

fn worker(
    rx: Receiver<Command>,
    shared: Arc<Mutex<Snapshot>>,
    quit: Arc<AtomicBool>,
    interrupted: Arc<AtomicBool>,
    process: ProcessSlot,
) {
    let mut track: Option<Track> = None;
    let mut sink: Option<Sink> = None;
    let mut state = Snapshot::default();
    let mut volume = 0.7f32;
    let mut scale = Scale::Auto;
    let mut warned = false;
    while !quit.load(Ordering::Acquire) {
        let wait = if state.playing {
            // The device/pipe supplies backpressure. Sleeping one chunk AFTER
            // decoding/writing makes the producer slower than the audio clock.
            // Keep this queue fed; control commands are polled between writes.
            Duration::ZERO
        } else {
            Duration::from_millis(CHUNK_MS)
        };
        match rx.recv_timeout(wait) {
            Ok(command) => {
                if matches!(
                    command,
                    Command::Open(..) | Command::Pause | Command::Stop | Command::Seek(_)
                ) {
                    interrupted.store(false, Ordering::Release);
                }
                match command {
                    Command::Open(path, play) => {
                        sink = None;
                        state.playing = false;
                        state.loading = true;
                        *shared.lock().unwrap_or_else(|e| e.into_inner()) = state.clone();
                        match Track::open(&path) {
                            Ok(opened) => {
                                state.header = Some(opened.header);
                                state.path = Some(path.clone());
                                state.position = 0;
                                state.playing = play;
                                announce(
                                    &mut state,
                                    "Track ready",
                                    format!(
                                        "{} · {} Hz · {} channel(s)",
                                        path.file_name().unwrap_or_default().to_string_lossy(),
                                        opened.header.rate,
                                        opened.header.channels
                                    ),
                                    false,
                                );
                                if let Some(message) = scale_advisory(&opened, scale) {
                                    announce(&mut state, "Playback scale", message, false);
                                }
                                track = Some(opened);
                                warned = false;
                            }
                            Err(error) => announce(&mut state, "Cannot open audio", error, true),
                        }
                        state.loading = false;
                    }
                    Command::Play => {
                        if let Some(t) = track.as_ref() {
                            if state.position >= t.header.frames {
                                state.position = 0;
                            }
                            state.playing = true;
                        }
                    }
                    Command::Pause => {
                        state.playing = false;
                        sink = None;
                    }
                    Command::Stop => {
                        state.playing = false;
                        state.position = 0;
                        sink = None;
                    }
                    Command::Seek(frame) => {
                        if let Some(t) = track.as_ref() {
                            state.position = frame.min(t.header.frames);
                            sink = None;
                        }
                    }
                    Command::Volume(value) => volume = value.clamp(0., 1.),
                    Command::Scale(value) => {
                        scale = value;
                        if let Some(t) = track.as_ref() {
                            if let Some(message) = scale_advisory(t, scale) {
                                announce(&mut state, "Playback scale", message, false);
                            }
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !state.playing {
            // Let the bars fall smoothly after pause/stop/EOF.
            for level in &mut state.vis {
                *level *= VIS_DECAY;
            }
        }
        if state.playing && !interrupted.load(Ordering::Acquire) {
            if let Some(t) = track.as_mut() {
                if state.position >= t.header.frames {
                    // EOF closes the stream and lets PipeWire drain the final block.
                    if let Some(output) = sink.as_mut() {
                        if let Err(error) = output.drain(&quit, &interrupted) {
                            announce(&mut state, "Audio output", error, true);
                        }
                    }
                    sink = None;
                    state.playing = false;
                    state.ended = state.ended.saturating_add(1);
                } else {
                    let count = (t.header.rate / 50)
                        .max(1)
                        .min((t.header.frames - state.position).min(u64::from(u32::MAX)) as u32);
                    let result = (|| {
                        let samples = t.frames(state.position, count)?;
                        if interrupted.load(Ordering::Acquire) {
                            return Err("Playback interrupted".into());
                        }
                        vis_levels(
                            &samples,
                            usize::from(t.header.channels),
                            t.header.rate,
                            t.header.format,
                            &mut state.vis,
                        );
                        let (bytes, altered) = stereo(
                            &samples,
                            t.header,
                            scale.effective_divisor(t.detected, t.peak),
                            volume,
                        );
                        if altered && !warned {
                            announce(
                                &mut state,
                                "Output level adjusted",
                                "Clipping/non-finite samples limited. Check PCM scale if needed."
                                    .into(),
                                false,
                            );
                            warned = true;
                        }
                        // A fresh pw-cat occasionally loses the race against the
                        // PipeWire server and dies before the first write; reopen
                        // the sink a few times before giving up and pausing.
                        let mut output_error: Option<String> = None;
                        for attempt in 0..3 {
                            if interrupted.load(Ordering::Acquire) {
                                output_error = Some("Playback interrupted".into());
                                break;
                            }
                            if attempt > 0 {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            if sink.is_none() {
                                match Sink::open(t.header.rate, process.clone()) {
                                    Ok(opened) => sink = Some(opened),
                                    Err(error) => {
                                        output_error = Some(error);
                                        continue;
                                    }
                                }
                            }
                            match sink
                                .as_mut()
                                .ok_or_else(|| "Audio output unavailable".to_string())?
                                .write(&bytes)
                            {
                                Ok(()) => {
                                    output_error = None;
                                    break;
                                }
                                Err(error) => {
                                    sink = None;
                                    output_error = Some(error);
                                }
                            }
                        }
                        match output_error {
                            Some(error) => Err(error),
                            None => Ok::<(), String>(()),
                        }
                    })();
                    match result {
                        Ok(()) => {
                            state.position += u64::from(count);
                        }
                        Err(error) if !interrupted.load(Ordering::Acquire) => {
                            state.playing = false;
                            sink = None;
                            announce(&mut state, "Playback stopped", error, true);
                        }
                        Err(_) => {
                            sink = None;
                        }
                    }
                }
            }
        }
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = state.clone();
    }
    drop(sink);
}

#[cfg(test)]
mod fft_tests {
    use super::*;

    #[test]
    fn sine_peaks_at_the_right_bin_and_conserves_energy() {
        let n = VIS_FFT;
        let mut real: Vec<f32> = (0..n)
            .map(|i| {
                let t = std::f64::consts::TAU * 1000. * f64::from(i as u32) / 48000.;
                (t.sin() * 20_000. / 32768.) as f32
            })
            .collect();
        let mut imag = vec![0f32; n];
        // Parseval before
        let time_power: f32 = real.iter().map(|v| v * v).sum();
        fft_inplace(&mut real, &mut imag);
        let freq_power: f32 = real.iter().zip(&imag).map(|(r, i)| r * r + i * i).sum();
        assert!(
            (freq_power - n as f32 * time_power).abs() / (n as f32 * time_power) < 0.01,
            "parseval: {freq_power} vs {}",
            n as f32 * time_power
        );
        let peak_bin = (0..n / 2)
            .max_by(|a, b| {
                (real[*a] * real[*a] + imag[*a] * imag[*a])
                    .total_cmp(&(real[*b] * real[*b] + imag[*b] * imag[*b]))
            })
            .unwrap();
        assert_eq!(peak_bin, 21, "1000 Hz at 48 kHz, N=1024");
    }
}
