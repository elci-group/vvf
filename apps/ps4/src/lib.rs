mod arena;
mod rvf;
#[global_allocator]
static HEAP: arena::Pool = arena::Pool;

use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use vvf_ps4::{Budget, Host, Ps4Decoder};
extern "C" {
    fn file_read(file: *mut c_void, buf: *mut u8, len: usize) -> isize;
    fn file_seek(file: *mut c_void, offset: i64, whence: i32) -> i64;
    fn vvf_log(message: *const std::ffi::c_char);
}

/// One line in the console startup log.
fn log(message: &str) {
    if let Ok(text) = std::ffi::CString::new(message) {
        unsafe { vvf_log(text.as_ptr()) };
    }
}

/// Largest file the player opens. Tiled video and VVFA audio are streamed,
/// so this bounds the offsets, not memory.
pub const MAX_FILE_BYTES: u64 = 6 << 30;
/// Decoder memory ceiling: 4.5 GiB of the 5 GiB base / 5.5 GiB Pro game pool.
/// It is a cap, not a reservation. Tiled files use what one 4K frame, its
/// scanout and the largest brick need; non-tiled files are read whole into it.
/// OpenOrbis' crt1 already requests an unlimited extended libc heap.
const VIDEO_BUDGET: usize = 9 << 29;

/// A C `FILE *` read through the player's stdio callbacks. Rust's own file
/// layer is not used on the console.
struct CFile(*mut c_void);
// The player owns the handle and calls the decoder on one thread.
unsafe impl Send for CFile {}

impl Read for CFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = unsafe { file_read(self.0, buf.as_mut_ptr(), buf.len()) };
        usize::try_from(n).map_err(|_| std::io::Error::other("read failed"))
    }
}

impl Seek for CFile {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let (offset, whence) = match pos {
            SeekFrom::Start(n) => (
                i64::try_from(n).map_err(|_| std::io::Error::other("seek range"))?,
                0,
            ),
            SeekFrom::Current(n) => (n, 1),
            SeekFrom::End(n) => (n, 2),
        };
        let at = unsafe { file_seek(self.0, offset, whence) };
        u64::try_from(at).map_err(|_| std::io::Error::other("seek failed"))
    }
}

/// Decode workers when threads work: one per title core. Six, or seven
/// once the shared 7th core (core 6) is verified usable (`opt_into_core6`).
/// Presentation, input and audio share those cores.
static CORES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(6);
fn workers() -> usize {
    CORES.load(Ordering::Relaxed)
}

/// Decode workers the player will use, for its start-up log.
#[no_mangle]
pub extern "C" fn vvf_workers() -> i32 {
    i32::try_from(workers()).unwrap_or(6)
}

/// Core 6, the 7th, as a bit of an affinity mask.
const CORE6: u64 = 1 << 6;

/// Opts the process into the 7th core. The system grants it to titles that
/// ask; whether it did is checked, not assumed: a thread pinned to core 6
/// alone must be seen running there, and threads created afterwards must be
/// allowed on it (the decoder's workers are created inside the decoder, so
/// they inherit the creator's mask). Every step is logged; on any refusal
/// the player keeps six cores.
fn opt_into_core6() {
    let all = 0x3f | CORE6;
    let try_now = || -> (i32, i32, u64, i32, bool) {
        let process = unsafe { vvf_process_affinity(all) };
        let main = unsafe { vvf_pin(all) };
        let probe = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(|| unsafe {
                let inherited = vvf_affinity();
                let pin = vvf_pin(CORE6);
                let t = std::time::Instant::now();
                let mut seen = false;
                while t.elapsed() < std::time::Duration::from_millis(200) {
                    if vvf_current_cpu() == 6 {
                        seen = true;
                        break;
                    }
                    std::thread::yield_now();
                }
                (inherited, pin, seen)
            })
            .ok()
            .and_then(|h| h.join().ok());
        let (inherited, pin, seen) = probe.unwrap_or((0, -1, false));
        (process, main, inherited, pin, seen && inherited & CORE6 != 0)
    };
    let mode = unsafe { vvf_cpumode_game() };
    let (process, main, inherited, pin, mut ok) = try_now();
    log(&format!(
        "core 6: game cpu mode {mode:#x}; process affinity rc {process:#x}, main thread rc {main:#x}; new thread mask {inherited:#x}, pinned to core 6 rc {pin:#x}: {}",
        if ok { "running there" } else { "not usable" }
    ));
    if !ok {
        // Ask for the 7-core game mode, then try again.
        for want in [5, 1] {
            let set = unsafe { vvf_set_cpumode_game(want) };
            let (process, main, inherited, pin, now) = try_now();
            log(&format!(
                "core 6: set game cpu mode {want} rc {set:#x}, now {:#x}; process rc {process:#x}, main rc {main:#x}; new thread mask {inherited:#x}, pin rc {pin:#x}: {}",
                unsafe { vvf_cpumode_game() },
                if now { "running there" } else { "not usable" }
            ));
            if now {
                ok = true;
                break;
            }
        }
    }
    if ok {
        CORES.store(7, Ordering::Relaxed);
    } else {
        // Back to the six title cores the threads were created with.
        unsafe {
            vvf_pin(0x3f);
        }
    }
}
/// Workers after a launch that found threaded playback had not finished.
const SAFE_WORKERS: usize = 3;
static FORCE_SERIAL: AtomicBool = AtomicBool::new(false);
static SAFE_MODE: AtomicBool = AtomicBool::new(false);

/// 1 after an unfinished threaded run: fewer workers, one window ahead.
#[no_mangle]
pub extern "C" fn vvf_safe_mode(on: i32) {
    SAFE_MODE.store(on != 0, Ordering::Relaxed);
}

/// Whether this process can start a thread. Probed once with a fallible
/// spawn, so a console that refuses threads gets the serial path instead of
/// an abort inside the decoder.
#[no_mangle]
pub extern "C" fn vvf_threads() -> i32 {
    i32::from(threads_start() && !FORCE_SERIAL.load(Ordering::Relaxed))
}

/// The probe itself, independent of the serial override: the audio thread
/// still runs when video decoding is forced onto one core.
fn threads_start() -> bool {
    static PROBE: OnceLock<bool> = OnceLock::new();
    *PROBE.get_or_init(|| {
        opt_into_core6();
        // The probe thread is created like a decoder worker, so where it may
        // run is where the workers may run.
        let probe = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(|| unsafe { (vvf_current_cpu(), vvf_affinity()) })
            .ok()
            .and_then(|h| h.join().ok());
        if let Some((cpu, mask)) = probe {
            let (main_cpu, main_mask, mode) = unsafe { (vvf_current_cpu(), vvf_affinity(), vvf_cpumode()) };
            log(&format!(
                "cpu: mode {mode}, {} cores reported; main thread on core {main_cpu}, affinity {main_mask:#x}; new threads on core {cpu}, affinity {mask:#x}",
                std::thread::available_parallelism().map_or(0, |n| n.get())
            ));
        }
        probe.is_some()
    })
}

extern "C" {
    fn vvf_cpu_us(which: i32) -> u64;
    fn vvf_current_cpu() -> i32;
    fn vvf_affinity() -> u64;
    fn vvf_cpumode() -> i32;
    fn vvf_pin(mask: u64) -> i32;
    fn vvf_process_affinity(mask: u64) -> i32;
    fn vvf_cpumode_game() -> i32;
    fn vvf_set_cpumode_game(mode: i32) -> i32;
}

/// CPU time the audio companion thread has used, in microseconds.
static AUDIO_CPU_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// CPU time of the process, the main thread and the audio thread over one
/// stretch of playback, as cores kept busy.
struct CpuMeter {
    wall: std::time::Instant,
    process: u64,
    main: u64,
    audio: u64,
}

impl CpuMeter {
    fn start() -> Self {
        unsafe {
            CpuMeter {
                wall: std::time::Instant::now(),
                process: vvf_cpu_us(0),
                main: vvf_cpu_us(1),
                audio: AUDIO_CPU_US.load(Ordering::Relaxed),
            }
        }
    }

    /// One log line for the stretch since the last call; starts the next.
    fn report(&mut self) -> String {
        let now = CpuMeter::start();
        let wall = now.wall.duration_since(self.wall).as_micros().max(1) as f64;
        let line = if now.process == u64::MAX || self.process == u64::MAX || now.main == u64::MAX {
            "cpu clocks unavailable".to_string()
        } else {
            let cores = |a: u64, b: u64| a.saturating_sub(b) as f64 / wall;
            let (process, main, audio) =
                (cores(now.process, self.process), cores(now.main, self.main), cores(now.audio, self.audio));
            format!(
                "cpu: {process:.2} cores busy = decode+other {:.2}, main {main:.2}, audio {audio:.2}; main on core {}",
                (process - main - audio).max(0.0),
                unsafe { vvf_current_cpu() }
            )
        };
        *self = now;
        line
    }
}

/// Test hook: 1 forces the single-thread window decoder.
#[no_mangle]
pub extern "C" fn vvf_force_serial(on: i32) {
    FORCE_SERIAL.store(on != 0, Ordering::Relaxed);
}

/// 4K ceiling for decoding; the player scales every picture to its 1080p surface.
fn video_budget() -> Option<(Host, Budget)> {
    let host = Host::pro();
    let workers = match (vvf_threads() == 1, SAFE_MODE.load(Ordering::Relaxed)) {
        (true, false) => workers(),
        (true, true) => SAFE_WORKERS,
        _ => 1,
    };
    Some((host, Budget::new(&host, VIDEO_BUDGET, workers, 1).ok()?))
}

/// # Safety
/// Input must remain readable for len bytes until playback returns.
#[no_mangle]
pub unsafe extern "C" fn play(data: *const u8, len: usize) -> i32 {
    let Some((host, budget)) = video_budget() else {
        return -1;
    };
    match Ps4Decoder::open_bytes(std::slice::from_raw_parts(data, len).to_vec(), host, budget) {
        Ok(d) => run(d),
        Err(_) => -1,
    }
}

/// # Safety
/// `file` must be an open `FILE *` that stays valid until playback returns.
#[no_mangle]
pub unsafe extern "C" fn play_file(file: *mut c_void) -> i32 {
    let Some((host, budget)) = video_budget() else {
        return -1;
    };
    match Ps4Decoder::open(CFile(file), host, budget) {
        Ok(d) => run(d),
        Err(e) => {
            log(&format!("open failed: {e:?}"));
            if matches!(e, vvf_ps4::Error::Limit(_)) { -6 } else { -1 }
        }
    }
}

extern "C" {
    fn vvf_show(src: *const u8, w: u32, h: u32, pitch: usize, pos_ms: u64, total_ms: u64, clear: i32) -> i32;
    fn vvf_controls(pos_ms: u64, total_ms: u64) -> i32;
    fn vvf_buffering(percent: u32, pos_ms: u64, total_ms: u64);
    fn vvf_audio_run(on: i32);
    fn vvf_healthy();
    fn companion_active() -> i32;
    fn companion_seek(ms: u64);
    fn companion_clock_ms() -> u64;
    fn companion_gen() -> u32;
    fn companion_base_ms() -> u64;
    fn companion_stopping() -> i32;
    fn companion_queue(samples: *const f32, frames: u32, gen: u32) -> i32;
}

/// Decoded frames waiting for the screen, held in the direct-memory heap.
/// The decode thread fills it and the main thread drains it, so the decoder
/// never waits while a frame is converted, shown or held for its time.
struct Queue {
    frames: std::collections::VecDeque<(u32, Vec<u8>)>,
    /// Emptied frame buffers, reused so a frame never allocates twice.
    free: Vec<Vec<u8>>,
    cap: usize,
    /// A seek starts a new generation at `start`; the decode thread drops
    /// the stream it was on.
    gen: u32,
    start: u32,
    stop: bool,
    /// The generation whose stream has ended, and whether it ended cleanly.
    ended: Option<(u32, bool)>,
    /// Frames decoded in this generation and the last tick decoded.
    decoded: u32,
    last: Option<u32>,
    /// Frames decoded since playback began, across seeks.
    decoded_total: u64,
}

struct Shared {
    q: Mutex<Queue>,
    cv: std::sync::Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The decoder reads its file through C stdio, and only the decode thread
/// touches it once playback starts.
struct SendDecoder(Ps4Decoder);
unsafe impl Send for SendDecoder {}

fn replaced() -> vvf_ps4::Error {
    vvf_ps4::Error::Invalid("stream replaced")
}

fn decode_thread(mut d: SendDecoder, shared: &Shared, threads: bool, ahead: usize) {
    let d = &mut d.0;
    loop {
        let (gen, start) = {
            let q = shared.lock();
            if q.stop {
                return;
            }
            (q.gen, q.start)
        };
        let result = d.stream(start, threads, ahead, &mut |tick, rgb| {
            let bytes = unsafe { std::slice::from_raw_parts(rgb.as_ptr().cast::<u8>(), rgb.len() * 3) };
            let mut q = shared.lock();
            while !q.stop && q.gen == gen && q.frames.len() >= q.cap {
                q = shared.cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if q.stop || q.gen != gen {
                return Err(replaced());
            }
            let mut buf = q.free.pop().unwrap_or_default();
            drop(q);
            buf.clear();
            buf.extend_from_slice(bytes);
            let mut q = shared.lock();
            if q.stop || q.gen != gen {
                q.free.push(buf);
                return Err(replaced());
            }
            q.frames.push_back((tick, buf));
            q.decoded += 1;
            q.decoded_total += 1;
            q.last = Some(tick);
            shared.cv.notify_all();
            Ok(())
        });
        let mut q = shared.lock();
        if q.gen == gen && !q.stop {
            if let Err(e) = &result {
                log(&format!("stream error: {e:?}"));
            }
            q.ended = Some((gen, result.is_ok()));
            shared.cv.notify_all();
            while !q.stop && q.gen == gen {
                q = shared.cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

/// Playback position. With an audio track the audio device is the clock and
/// pausing it stops the clock; without one, wall time that stops on pause.
struct Clock {
    audio: bool,
    base: u64,
    since: Option<std::time::Instant>,
}

impl Clock {
    fn ms(&self) -> u64 {
        if self.audio {
            unsafe { companion_clock_ms() }
        } else {
            self.base + self.since.map_or(0, |t| t.elapsed().as_millis() as u64)
        }
    }
    fn resume(&mut self, at: u64) {
        if self.audio {
            unsafe { vvf_audio_run(1) };
        } else {
            self.base = at;
            self.since = Some(std::time::Instant::now());
        }
    }
    fn pause(&mut self) {
        if self.audio {
            unsafe { vvf_audio_run(0) };
        } else {
            self.base = self.ms();
            self.since = None;
        }
    }
}

/// Decode rate of the current stream, as the desktop player measures it:
/// the lower of the rate since the stream began and over the last 10 s.
struct Rate {
    began: std::time::Instant,
    samples: std::collections::VecDeque<(std::time::Instant, u32)>,
}

impl Rate {
    fn new() -> Self {
        Rate { began: std::time::Instant::now(), samples: Default::default() }
    }
    fn sample(&mut self, decoded: u32) {
        let now = std::time::Instant::now();
        if self.samples.back().map_or(true, |s| now.duration_since(s.0).as_millis() >= 250) {
            self.samples.push_back((now, decoded));
        }
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0).as_secs() >= 10 {
            self.samples.pop_front();
        }
    }
    /// Frames per second, or None in the first second.
    fn fps(&self, decoded: u32) -> Option<f64> {
        let overall = self.began.elapsed().as_secs_f64();
        if overall < 1.0 {
            return None;
        }
        let mut fps = decoded as f64 / overall;
        if let Some(&(t, n)) = self.samples.front() {
            let secs = t.elapsed().as_secs_f64().max(1.0);
            fps = fps.min(decoded.saturating_sub(n) as f64 / secs);
        }
        Some(fps)
    }
}

/// Play the clip from tick 0. Decoding runs on its own thread into a frame
/// buffer. Like the desktop `vvf play`, playback starts (or restarts after
/// the buffer runs dry) only when the measured decode rate, with a 25%
/// margin, says the rest of the clip will arrive before it is due, or when
/// the buffer is full. The picture is the master: when it waits, the audio
/// waits with it, so no frame is skipped for being slow to decode.
fn run(d: Ps4Decoder) -> i32 {
    let (n, b) = d.timebase();
    let us = (1000000u64 * n as u64 / b.max(1) as u64).clamp(1000, 5000000) as u32;
    let total = d.frame_count();
    let threads = vvf_threads() == 1;
    let (width, height) = (d.width(), d.height());
    let heap = arena::vvf_memory_init() as usize;
    let safe = SAFE_MODE.load(Ordering::Relaxed);
    let ahead = if heap >= 1 << 30 && !safe { 2 } else { 1 };
    // Leave the decoder its working memory; the rest of the heap buffers frames.
    let frame_bytes = width as usize * height as usize * 3;
    let reserve: usize = if width as u64 * height as u64 > 1920 * 1080 { 5 << 29 } else { 1 << 30 };
    let cap_bytes = heap.checked_sub(reserve).filter(|&b| b >= 256 << 20).unwrap_or(256 << 20);
    let cap = (cap_bytes / frame_bytes.max(1)).clamp(4, (total as usize).max(4));
    let workers = if threads { if safe { SAFE_WORKERS } else { self::workers() } } else { 1 };
    log(&format!(
        "video {width}x{height} {total} frames; decode {} on {workers} worker(s), {ahead} window(s) ahead; buffer {cap} frames ({} MiB)",
        if threads { "progressive" } else { "serial windows" },
        cap * frame_bytes >> 20
    ));
    let shared = Shared {
        q: Mutex::new(Queue {
            frames: Default::default(),
            free: Vec::new(),
            cap,
            gen: 0,
            start: 0,
            stop: false,
            ended: None,
            decoded: 0,
            last: None,
            decoded_total: 0,
        }),
        cv: std::sync::Condvar::new(),
    };
    let audio = unsafe { companion_active() } != 0;
    std::thread::scope(|s| {
        let sh = &shared;
        let decoder = SendDecoder(d);
        let spawned = std::thread::Builder::new()
            .name("vvf-decode".into())
            .stack_size(8 << 20)
            .spawn_scoped(s, move || decode_thread(decoder, sh, threads, ahead));
        if spawned.is_err() {
            log("decode thread: could not start");
            return -1;
        }
        let rc = present_loop(sh, total, us, width, height, audio);
        let mut q = shared.lock();
        q.stop = true;
        shared.cv.notify_all();
        rc
    })
}

fn present_loop(shared: &Shared, total: u32, us: u32, width: u32, height: u32, audio: bool) -> i32 {
    use std::time::{Duration, Instant};
    let tick_ms = |t: u32| t as u64 * us as u64 / 1000;
    let total_ms = tick_ms(total);
    let period = us as f64 / 1e6;
    let mut clock = Clock { audio, base: 0, since: None };
    let (mut playing, mut pos, mut clear) = (false, 0u32, true);
    let mut rate = Rate::new();
    let mut waiting = Instant::now();
    let mut last_ui: Option<Instant> = None;
    let (mut shown, mut rebuffers, mut skipped) = (0u64, 0u32, 0u32);
    let (mut show_us, mut show_n) = (0u64, 0u32);
    let (mut healthy, mut next_log) = (false, 240u64);
    let mut meter = CpuMeter::start();
    let started = Instant::now();
    loop {
        let before = clock.ms();
        let polled = Instant::now();
        let action = unsafe { vvf_controls(tick_ms(pos), total_ms) };
        if playing && !audio && polled.elapsed() > Duration::from_millis(100) {
            // Paused by the user: hold the wall clock where it was.
            clock.resume(before);
        }
        match action {
            0 => {}
            1 => return 1,
            2 | 3 => {
                let step = 5_000_000 / us;
                let target = if action == 2 { pos.saturating_sub(step) } else { pos.saturating_add(step).min(total - 1) };
                let mut q = shared.lock();
                let drained: Vec<_> = q.frames.drain(..).map(|f| f.1).collect();
                q.free.extend(drained);
                q.gen += 1;
                q.start = target;
                q.decoded = 0;
                q.last = None;
                shared.cv.notify_all();
                drop(q);
                unsafe { companion_seek(tick_ms(target)) };
                clock.pause();
                clock.base = tick_ms(target);
                (playing, pos, clear) = (false, target, true);
                rate = Rate::new();
                waiting = Instant::now();
                log(&format!("seek to frame {target}"));
                continue;
            }
            _ => return -3,
        }
        let mut q = shared.lock();
        rate.sample(q.decoded);
        let fps = rate.fps(q.decoded);
        let ended = q.ended.filter(|e| e.0 == q.gen).map(|e| e.1);
        let buffered = q.frames.len();
        if q.decoded_total >= next_log {
            next_log += 240;
            let line = format!(
                "decoded {}: {} fps decode, {buffered} buffered, {shown} shown, {rebuffers} rebuffers, {skipped} skipped, display {:.1} ms/frame, heap {} MiB",
                q.decoded_total,
                fps.map_or("?".into(), |f| format!("{f:.2}")),
                show_us as f64 / 1000. / show_n.max(1) as f64,
                arena::vvf_memory_used() >> 20
            );
            drop(q);
            log(&line);
            log(&meter.report());
            if !healthy {
                healthy = true;
                unsafe { vvf_healthy() };
            }
            continue;
        }
        if !playing {
            if buffered == 0 && ended.is_some() {
                log(&format!("end after {:.1} s: {shown} shown, {rebuffers} rebuffers", started.elapsed().as_secs_f64()));
                return if ended == Some(true) { 0 } else { -2 };
            }
            let next = q.last.map_or(q.start, |t| t + 1);
            let remaining = if ended.is_some() { 0 } else { total.saturating_sub(next) } as f64;
            // Frames that must be buffered before the decoder, at its
            // measured rate less a 25% margin, stays ahead to the end.
            let needed = fps.map(|f| {
                let f = f / 1.25;
                if f <= 0.0 { f64::INFINITY } else { (remaining / (f * period) - remaining).max(1.0) }
            });
            let ready = buffered > 0
                && (ended.is_some() || buffered >= q.cap || needed.is_some_and(|n| buffered as f64 >= n));
            if ready {
                let front = q.frames[0].0;
                drop(q);
                playing = true;
                clock.resume(tick_ms(front));
                log(&format!(
                    "play from frame {front} after {:.1} s: {buffered} buffered, decode {} fps",
                    waiting.elapsed().as_secs_f64(),
                    fps.map_or("?".into(), |f| format!("{f:.2}"))
                ));
                continue;
            }
            let target = needed.map_or(q.cap as f64, |n| n.min(q.cap as f64)).max(1.0);
            let percent = ((buffered as f64 / target * 100.0) as u32).min(99);
            drop(q);
            if last_ui.map_or(true, |t| t.elapsed() >= Duration::from_millis(250)) {
                unsafe { vvf_buffering(percent, tick_ms(pos), total_ms) };
                last_ui = Some(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let Some(&(tick, _)) = q.frames.front() else {
            if let Some(ok) = ended {
                drop(q);
                log(&format!("end after {:.1} s: {shown} shown, {rebuffers} rebuffers", started.elapsed().as_secs_f64()));
                return if ok { 0 } else { -2 };
            }
            drop(q);
            clock.pause();
            playing = false;
            rebuffers += 1;
            waiting = Instant::now();
            last_ui = None;
            log(&format!("buffer empty at frame {pos}: waiting for the decoder"));
            continue;
        };
        let due = tick_ms(tick);
        let now = clock.ms();
        if now + 1 < due {
            drop(q);
            std::thread::sleep(Duration::from_millis((due - now - 1).min(10)));
            continue;
        }
        let (_, frame) = q.frames.pop_front().expect("front frame");
        // Showing a frame cannot keep up only if the screen is slower than
        // the frame rate; then a late frame with a due successor is skipped.
        let late = now > due + (2.0 * period * 1000.0) as u64
            && q.frames.front().is_some_and(|&(t, _)| tick_ms(t) <= now);
        shared.cv.notify_all();
        drop(q);
        let mut rc = 0;
        if late {
            skipped += 1;
        } else {
            let t = Instant::now();
            rc = unsafe { vvf_show(frame.as_ptr(), width, height, width as usize * 3, due, total_ms, clear as i32) };
            show_us += t.elapsed().as_micros() as u64;
            show_n += 1;
            clear = false;
        }
        (pos, shown) = (tick, shown + 1);
        shared.lock().free.push(frame);
        if rc != 0 {
            return if rc == 1 { 1 } else { -1 };
        }
    }
}

use std::io::Cursor;
use vvf_container::audio::{self, seek::IndexedDecoder, Format};
extern "C" {
    fn queue_pcm(samples: *const f32, frames: u32, at_ms: u64, total_ms: u64) -> i32;
}

// VVF never reduces audio clarity. The PS4 output is 48 kHz float stereo
// (SDL AUDIO_F32SYS = sceAudioOut FLOAT_STEREO), so 16- and 24-bit integer
// and f32 tracks at 48 kHz reach the device sample for sample. The scale is
// fixed per track from its whole-track peak (no gain changes mid-play). Only
// other rates are resampled, because the device clock is 48 kHz: that uses
// a Kaiser-windowed sinc, not linear interpolation.

/// Same integer presentation scales as the desktop VVFA engine.
fn divisor(peak: u64) -> f32 {
    match peak {
        0..=32768 => 32768.,
        32769..=8388608 => 8388608.,
        _ => 2147483648.,
    }
}

/// Sinc taps on each side of the output instant, in input samples at
/// 48 kHz or below (more when decimating, to keep the transition width).
const SINC_HALF: usize = 32;
/// Table steps per input sample; entries between steps are interpolated.
const SINC_STEPS: usize = 1024;
/// Kaiser beta for about 90 dB stopband.
const SINC_BETA: f64 = 9.0;

struct Resampler {
    /// Half-width in input samples.
    half: usize,
    /// Kernel sampled every 1/SINC_STEPS input samples over 0..=half.
    table: Vec<f32>,
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, q) = (1.0, 1.0, x * x / 4.0);
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

impl Resampler {
    fn new(rate: u32) -> Self {
        // Cutoff in cycles per input sample: the lower Nyquist, less a 3%
        // guard band for the transition.
        let cutoff = 0.5 * (48000f64 / rate as f64).min(1.0) * 0.97;
        let half = (SINC_HALF as f64 * (rate as f64 / 48000.).max(1.)).ceil() as usize;
        let norm = bessel_i0(SINC_BETA);
        let table = (0..=half * SINC_STEPS)
            .map(|i| {
                let x = i as f64 / SINC_STEPS as f64;
                let r = x / half as f64;
                let window = bessel_i0(SINC_BETA * (1. - r * r).max(0.).sqrt()) / norm;
                let arg = std::f64::consts::PI * 2. * cutoff * x;
                let sinc = if x == 0. { 1. } else { arg.sin() / arg };
                (2. * cutoff * sinc * window) as f32
            })
            .collect();
        Resampler { half, table }
    }
    fn kernel(&self, distance: f64) -> f32 {
        let at = distance.abs() * SINC_STEPS as f64;
        let i = at as usize;
        if i + 1 >= self.table.len() {
            return 0.;
        }
        let f = (at - i as f64) as f32;
        self.table[i] + (self.table[i + 1] - self.table[i]) * f
    }
}

/// An open track with its fixed presentation scale.
struct Track<R> {
    decoder: IndexedDecoder<R>,
    scale: f32,
    resampler: Option<Resampler>,
}

fn open_audio<R: Read + Seek>(input: R) -> Result<Track<R>, &'static str> {
    let mut decoder = IndexedDecoder::open(
        input,
        audio::Limits {
            max_bytes: MAX_FILE_BYTES as usize,
            max_samples: 1 << 34,
        },
        16 << 20,
    )?;
    let h = decoder.header();
    if h.frames == 0 || !(8000..=192000).contains(&h.rate) || !(1..=2).contains(&h.channels) {
        return Err("unsupported");
    }
    // VVFA I32 has no bit-depth field: scan every block once so the scale
    // never changes while playing.
    let mut scale = 1.;
    if h.format == Format::I32 {
        let started = std::time::Instant::now();
        let mut peak = 0u64;
        for index in 0..decoder.entries().len() {
            let block = decoder.read_block(index)?;
            for s in &block.samples {
                peak = peak.max(i64::from(*s).unsigned_abs());
            }
        }
        scale = divisor(peak);
        log(&format!(
            "audio: peak {peak} -> scale {scale}, scanned in {} ms",
            started.elapsed().as_millis()
        ));
    }
    let resampler = (h.rate != 48000).then(|| Resampler::new(h.rate));
    Ok(Track { decoder, scale, resampler })
}

/// Output frames at 48 kHz in the track.
fn output_frames<R: Read + Seek>(track: &Track<R>) -> u64 {
    let h = track.decoder.header();
    h.frames * 48000 / h.rate as u64
}

/// 48 kHz stereo f32 for output frames `pos..pos + 2048` (clipped to the
/// track). Bit-exact at 48 kHz for integer tracks up to 24 bits and for
/// float tracks; windowed-sinc resampled otherwise.
fn audio_block<R: Read + Seek>(track: &mut Track<R>, pos: u64) -> Result<Vec<f32>, &'static str> {
    let h = track.decoder.header();
    let rate = h.rate as u64;
    let channels = h.channels as usize;
    let end = (pos + 2048).min(output_frames(track));
    let half = track.resampler.as_ref().map_or(0, |r| r.half as u64);
    // Input frames that can contribute, with sinc context on both sides.
    let centre_first = pos * rate / 48000;
    let centre_last = (end - 1) * rate / 48000;
    let first = centre_first.saturating_sub(half);
    let last = (centre_last + half + 1).min(h.frames);
    let block = track.decoder.read_frames(first, (last - first) as u32)?;
    let scale = track.scale;
    let sample = |frame: u64, c: usize| -> f32 {
        if frame < first || frame >= last {
            return 0.;
        }
        let v = block[(frame - first) as usize * channels + c % channels];
        let v = match h.format {
            Format::I32 => v as f32 / scale,
            Format::F32Bits => f32::from_bits(v as u32),
        };
        if v.is_finite() {
            v
        } else {
            0.
        }
    };
    let mut pcm = Vec::with_capacity(4096);
    let mut weights = Vec::with_capacity(2 * half as usize + 1);
    for frame in pos..end {
        let Some(r) = &track.resampler else {
            pcm.push(sample(frame, 0).clamp(-1., 1.));
            pcm.push(sample(frame, 1).clamp(-1., 1.));
            continue;
        };
        let centre = frame * rate / 48000;
        let fraction = (frame * rate % 48000) as f64 / 48000.;
        let from = centre.saturating_sub(half);
        weights.clear();
        weights.extend((from..=centre + half).map(|k| r.kernel(k as f64 - centre as f64 - fraction)));
        for c in 0..2 {
            let mut acc = 0f64;
            for (k, w) in (from..).zip(&weights) {
                acc += f64::from(sample(k, c)) * f64::from(*w);
            }
            pcm.push((acc as f32).clamp(-1., 1.));
        }
    }
    Ok(pcm)
}

fn audio_track<R: Read + Seek>(input: R) -> Result<i32, &'static str> {
    let mut track = open_audio(input)?;
    let total = output_frames(&track);
    let mut pos = 0;
    while pos < total {
        let pcm = audio_block(&mut track, pos)?;
        let end = pos + pcm.len() as u64 / 2;
        match unsafe { queue_pcm(pcm.as_ptr(), (end - pos) as u32, pos / 48, total / 48) } {
            0 => pos = end,
            1 => return Ok(1),
            2 => pos = pos.saturating_sub(240000),
            3 => pos = (pos + 240000).min(total - 1),
            _ => return Err("device"),
        }
    }
    Ok(0)
}

/// The audio track of a video, decoded on its own thread. The player owns
/// the clock, generation and stop flag; this thread restarts at the
/// player's base position whenever the generation changes.
fn companion_loop(file: CFile) {
    let mut track = match open_audio(file) {
        Ok(t) => t,
        Err(e) => return log(&format!("audio track: {e}")),
    };
    let total = output_frames(&track);
    let h = track.decoder.header();
    log(&format!("audio track: {} Hz, {} ch, {} s", h.rate, h.channels, total / 48000));
    let (mut gen, mut pos) = (u32::MAX, 0);
    while unsafe { companion_stopping() } == 0 {
        AUDIO_CPU_US.store(unsafe { vvf_cpu_us(1) }, Ordering::Relaxed);
        let current = unsafe { companion_gen() };
        if current != gen {
            gen = current;
            pos = (unsafe { companion_base_ms() } * 48).min(total);
        }
        if pos >= total {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        let pcm = match audio_block(&mut track, pos) {
            Ok(pcm) => pcm,
            Err(e) => return log(&format!("audio track: {e}")),
        };
        let frames = (pcm.len() / 2) as u32;
        if unsafe { companion_queue(pcm.as_ptr(), frames, gen) } == 0 {
            pos += frames as u64;
        }
    }
}

static COMPANION: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// # Safety
/// `file` must be an open `FILE *` that stays valid until `companion_join`.
#[no_mangle]
pub unsafe extern "C" fn companion_start(file: *mut c_void) -> i32 {
    if !threads_start() {
        return -1;
    }
    let file = CFile(file);
    let spawned = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || companion_loop(file));
    match (spawned, COMPANION.lock()) {
        (Ok(handle), Ok(mut slot)) => {
            *slot = Some(handle);
            0
        }
        _ => -1,
    }
}

/// Waits for the audio thread after the player has set its stop flag.
#[no_mangle]
pub extern "C" fn companion_join() {
    let handle = COMPANION.lock().ok().and_then(|mut slot| slot.take());
    if let Some(handle) = handle {
        let _ = handle.join();
    }
}

/// # Safety
/// Input must remain readable for len bytes until playback returns.
#[no_mangle]
pub unsafe extern "C" fn play_audio(data: *const u8, len: usize) -> i32 {
    audio_track(Cursor::new(std::slice::from_raw_parts(data, len))).unwrap_or(-1)
}

/// # Safety
/// `file` must be an open `FILE *` that stays valid until playback returns.
#[no_mangle]
pub unsafe extern "C" fn play_audio_file(file: *mut c_void) -> i32 {
    audio_track(CFile(file)).unwrap_or(-1)
}


/// Decode benchmark for the PS4 60 fps study (docs/evidence/ps4-fastmode).
///
/// - RVF prototype, split tables: an output check, then timed runs on one
///   core, six, and every decode core. Each core loops over the clip and
///   the frames finished in the time are counted, so a slower shared core
///   (core 6) adds what it can instead of holding up a fixed share.
/// - When `vvf` is given, the current decoder on the same clip: one window
///   on one core, then the progressive decoder on every decode core with
///   several per-brick frame lookaheads and windows ahead, to find what
///   keeps the cores busy.
///
/// Every line gives frames per second, the cores kept busy (process CPU
/// time over wall time) and PS4 cycles per pixel at 1.6 GHz from those
/// cores. A progress bar and the lines so far are drawn while it runs. No
/// picture is shown. Writes the report into `out` and the log.
///
/// # Safety
/// `rvf` must be an open `FILE *`; `vvf` an open `FILE *` or null; `out`
/// writable for `cap` bytes. Call it on the thread that owns the window.
#[no_mangle]
pub unsafe extern "C" fn vvf_bench(rvf: *mut c_void, vvf: *mut c_void, out: *mut std::ffi::c_char, cap: usize) -> i32 {
    arena::vvf_memory_init();
    let mut bench = Bench::new(!vvf.is_null());
    let rc = run_bench(rvf, vvf, &mut bench);
    if rc != 0 {
        bench.say("benchmark stopped early".into());
    }
    bench.show(1000, "done");
    let text = bench.lines.join("\n");
    if !out.is_null() && cap > 0 {
        let n = text.len().min(cap - 1);
        std::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), n);
        *out.add(n) = 0;
    }
    rc
}

extern "C" {
    fn vvf_bench_progress(permille: i32, label: *const std::ffi::c_char, report: *const std::ffi::c_char);
    fn vvf_rusage_us() -> u64;
}

/// Seconds the timed runs measure, after a warm-up for the progressive ones.
const TIMED_SECS: f64 = 12.0;
const WARM_SECS: f64 = 5.0;
/// Progressive settings tried: (frame lookahead per brick, windows ahead).
/// (2, 2) is what playback uses.
const SWEEP: [(usize, usize); 4] = [(2, 2), (16, 2), (64, 2), (64, 3)];

/// The report so far and where the run is, in expected PS4 seconds.
struct Bench {
    lines: Vec<String>,
    total: f64,
    done: f64,
}

impl Bench {
    fn new(vvf: bool) -> Self {
        let rvf = 17.0 + 3.0 * TIMED_SECS;
        let vvf = if vvf { 35.0 + SWEEP.len() as f64 * (WARM_SECS + TIMED_SECS) } else { 0.0 };
        Bench { lines: Vec::new(), total: rvf + vvf, done: 0.0 }
    }

    fn say(&mut self, line: String) {
        log(&line);
        self.lines.push(line);
    }

    fn show(&self, permille: i32, label: &str) {
        let label = std::ffi::CString::new(label).unwrap_or_default();
        let report = std::ffi::CString::new(self.lines.join("\n")).unwrap_or_default();
        unsafe { vvf_bench_progress(permille, label.as_ptr(), report.as_ptr()) };
    }

    /// Runs `work` on a helper thread while this thread redraws the bar
    /// every 100 ms from `fraction` (0..=1 of this step). Without threads
    /// the work runs here, with the bar drawn once.
    fn step<R: Send>(
        &mut self,
        weight: f64,
        label: &str,
        fraction: &(dyn Fn() -> f64 + Sync),
        work: impl FnOnce() -> R + Send,
    ) -> R {
        let permille = |done: f64, f: f64, total: f64| ((done + weight * f.clamp(0.0, 1.0)) / total * 1000.0) as i32;
        self.show(permille(self.done, 0.0, self.total), label);
        let result = if vvf_threads() == 1 {
            std::thread::scope(|s| {
                let handle = s.spawn(work);
                while !handle.is_finished() {
                    self.show(permille(self.done, fraction(), self.total), label);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                handle.join()
            })
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
        } else {
            work()
        };
        self.done += weight;
        result
    }
}

/// Cores kept busy over a stretch: process CPU time over wall time.
struct Busy {
    wall: std::time::Instant,
    cpu: u64,
}

impl Busy {
    fn start() -> Self {
        Busy { wall: std::time::Instant::now(), cpu: unsafe { vvf_rusage_us() } }
    }

    /// (seconds, cores busy) since `start`; cores NaN without a CPU clock.
    fn read(&self) -> (f64, f64) {
        let secs = self.wall.elapsed().as_secs_f64().max(1e-6);
        let cpu = unsafe { vvf_rusage_us() };
        let busy = if cpu == u64::MAX || self.cpu == u64::MAX {
            f64::NAN
        } else {
            cpu.saturating_sub(self.cpu) as f64 / 1e6 / secs
        };
        (secs, busy)
    }
}

/// "X fps, B cores busy, C cycles/px": cycles from the busy cores, or from
/// `cores` when the CPU clock is unavailable.
fn rate(frames: usize, secs: f64, busy: f64, cores: usize, pixels: f64) -> String {
    let fps = frames as f64 / secs.max(1e-6);
    let used = if busy.is_finite() { busy } else { cores as f64 };
    format!(
        "{fps:.2} fps, {} cores busy, {:.0} cycles/px at 1.6 GHz",
        if busy.is_finite() { format!("{busy:.2}") } else { "?".into() },
        used * 1.6e9 / (fps.max(1e-9) * pixels)
    )
}

unsafe fn run_bench(rvf: *mut c_void, vvf: *mut c_void, bench: &mut Bench) -> i32 {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    let mut data = Vec::new();
    bench.show(0, "reading the RVF file");
    if CFile(rvf).read_to_end(&mut data).is_err() {
        bench.say("RVF: read failed".into());
        return -1;
    }
    let h = match rvf::header(&data) {
        Ok(h) => h,
        Err(e) => {
            bench.say(format!("RVF: {e}"));
            return -1;
        }
    };
    let pixels = (h.width * h.height) as f64;
    bench.say(format!(
        "RVF {}x{}, {} frames, {}-bit tables, {:.1} MB/frame; {} decode cores",
        h.width,
        h.height,
        h.frames,
        h.m_bits,
        data.len() as f64 / h.frames.max(1) as f64 / 1e6,
        workers()
    ));
    // Check the decode before timing it: FNV-1a over every output frame.
    let count = AtomicUsize::new(0);
    let frames = h.frames.max(1) as f64;
    let checked = bench.step(17.0, "RVF output check", &|| count.load(Ordering::Relaxed) as f64 / frames, || {
        let mut sum = 0xcbf2_9ce4_8422_2325u64;
        let n = rvf::decode(&data, "split", usize::MAX, &mut |rgb| {
            for chunk in rgb.chunks_exact(8) {
                let word = u64::from_le_bytes(chunk.try_into().unwrap_or([0; 8]));
                sum = (sum ^ word).wrapping_mul(0x0000_0100_0000_01b3);
            }
            count.fetch_add(1, Ordering::Relaxed);
            true
        });
        n.map(|n| (n, sum))
    });
    match checked {
        Ok((n, sum)) => bench.say(format!("RVF output check: {n} frames, FNV {sum:016x}")),
        Err(e) => {
            bench.say(format!("RVF: {e}"));
            return -1;
        }
    }
    let mut counts = vec![1, 6];
    if workers() > 6 {
        counts.push(workers());
    }
    for _ in counts.len()..3 {
        bench.done += TIMED_SECS;
    }
    for cores in counts {
        let label = format!("RVF split tables, {cores} core{}", if cores == 1 { "" } else { "s" });
        let (frames, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        let started = std::time::Instant::now();
        let fraction = || started.elapsed().as_secs_f64() / TIMED_SECS;
        let (n, secs, busy) = bench.step(TIMED_SECS, &label, &fraction, || {
            std::thread::scope(|s| {
                for _ in 0..cores {
                    let (data, frames, stop) = (&data, &frames, &stop);
                    let _ = std::thread::Builder::new().stack_size(1 << 20).spawn_scoped(s, move || {
                        while !stop.load(Ordering::Relaxed) {
                            let _ = rvf::decode(data, "split", usize::MAX, &mut |_| {
                                frames.fetch_add(1, Ordering::Relaxed);
                                !stop.load(Ordering::Relaxed)
                            });
                        }
                    });
                }
                let busy = Busy::start();
                let base = frames.load(Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_secs_f64(TIMED_SECS));
                let n = frames.load(Ordering::Relaxed) - base;
                let (secs, cores_busy) = busy.read();
                stop.store(true, Ordering::Relaxed);
                (n, secs, cores_busy)
            })
        });
        bench.say(format!("{label}: {}", rate(n, secs, busy, cores, pixels)));
    }
    if vvf.is_null() {
        return 0;
    }
    bench_vvf(vvf, bench)
}

unsafe fn bench_vvf(file: *mut c_void, bench: &mut Bench) -> i32 {
    use std::sync::atomic::AtomicUsize;
    let Some((host, budget)) = video_budget() else {
        bench.say("VVF: no decoder budget".into());
        return -1;
    };
    let d = match Ps4Decoder::open(CFile(file), host, budget) {
        Ok(d) => d,
        Err(e) => {
            bench.say(format!("VVF: {e:?}"));
            return -1;
        }
    };
    let pixels = f64::from(d.width()) * f64::from(d.height());
    let total = d.frame_count();
    let mut d = SendDecoder(d);
    // The RVF clip starts about 30 s in: the 64-frame window at frame 704.
    let start = 704.min(total.saturating_sub(1));
    let count = AtomicUsize::new(0);
    let serial = bench.step(35.0, "VVF, one window on 1 core", &|| count.load(Ordering::Relaxed) as f64 / 64.0, || {
        let busy = Busy::start();
        let result = d.0.stream(start, false, 1, &mut |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            if count.load(Ordering::Relaxed) >= 64 {
                Err(replaced())
            } else {
                Ok(())
            }
        });
        let (secs, cores) = busy.read();
        (result, secs, cores)
    });
    let n = count.load(Ordering::Relaxed);
    if n == 0 {
        bench.say(format!("VVF: {:?}", serial.0));
        return -1;
    }
    bench.say(format!("VVF serial, 1 core: {}", rate(n, serial.1, serial.2, 1, pixels)));
    if vvf_threads() != 1 {
        return 0;
    }
    let cores = workers();
    for (lookahead, ahead) in SWEEP {
        let label = format!("VVF progressive, {cores} workers, lookahead {lookahead}, {ahead} windows");
        let started = std::time::Instant::now();
        let fraction = || started.elapsed().as_secs_f64() / (WARM_SECS + TIMED_SECS);
        let (result, measured) = bench.step(WARM_SECS + TIMED_SECS, &label, &fraction, || {
            let begun = std::time::Instant::now();
            let mut n = 0usize;
            let mut base: Option<(usize, Busy)> = None;
            let mut measured = None;
            let result = d.0.stream_with(start, true, lookahead, ahead, &mut |_, _| {
                n += 1;
                let t = begun.elapsed().as_secs_f64();
                match &base {
                    None if t >= WARM_SECS => base = Some((n, Busy::start())),
                    Some((first, busy)) if t >= WARM_SECS + TIMED_SECS => {
                        let (secs, cores) = busy.read();
                        measured = Some((n - first, secs, cores));
                        return Err(replaced());
                    }
                    _ => {}
                }
                Ok(())
            });
            (result, measured)
        });
        match measured {
            Some((n, secs, busy)) => bench.say(format!("{label}: {}", rate(n, secs, busy, cores, pixels))),
            None => bench.say(format!("{label}: ended early, {result:?}")),
        }
    }
    0
}

#[cfg(test)]
mod audio_tests {
    use super::*;

    /// Host stand-in for the player's C logger.
    #[no_mangle]
    extern "C" fn vvf_log(_message: *const std::ffi::c_char) {}

    fn vvfa(rate: u32, channels: u16, samples: Vec<i32>) -> Vec<u8> {
        let a = audio::Audio { rate, channels, format: Format::I32, samples };
        audio::encode(&a, audio::Options::default(), audio::Limits::default()).unwrap()
    }

    fn render(bytes: &[u8]) -> Vec<f32> {
        let mut track = open_audio(Cursor::new(bytes.to_vec())).unwrap();
        let total = output_frames(&track);
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < total {
            let pcm = audio_block(&mut track, pos).unwrap();
            pos += pcm.len() as u64 / 2;
            out.extend(pcm);
        }
        out
    }

    #[test]
    fn forty_eight_khz_24_bit_is_bit_exact() {
        // Quiet 24-bit opening, then loud: one fixed scale, no truncation.
        let mut s: Vec<i32> = (0..9000).map(|i| (i * 37 % 4001) - 2000).collect();
        s.extend((0..9000).map(|i| (i * 7919 % 16_000_001) - 8_000_000));
        let out = render(&vvfa(48000, 2, s.clone()));
        assert_eq!(out.len(), s.len());
        for (o, i) in out.iter().zip(&s) {
            assert_eq!(*o * 8_388_608., *i as f32);
        }
    }

    #[test]
    fn mono_16_bit_is_duplicated_exactly() {
        let s: Vec<i32> = (0..5000).map(|i| (i * 13 % 65535) - 32767).collect();
        let out = render(&vvfa(48000, 1, s.clone()));
        for (i, v) in s.iter().enumerate() {
            assert_eq!(out[2 * i] * 32768., *v as f32);
            assert_eq!(out[2 * i + 1], out[2 * i]);
        }
    }

    #[test]
    fn resampling_is_transparent() {
        // A 1 kHz and a 15 kHz tone at 44.1 and 96 kHz against the ideal
        // 48 kHz signal. Linear interpolation scores ~40 dB at 15 kHz.
        for rate in [44100u32, 96000] {
            for hz in [1000f64, 15000.] {
                let n = rate as usize / 2;
                let amp = 0.5 * 8_388_608.;
                let s: Vec<i32> = (0..n)
                    .flat_map(|i| {
                        let v = (amp * (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin()).round() as i32;
                        [v, -v]
                    })
                    .collect();
                let out = render(&vvfa(rate, 2, s));
                let (mut sig, mut err) = (0f64, 0f64);
                let frames = out.len() / 2;
                for f in 2000..frames - 2000 {
                    let ideal = 0.5 * (std::f64::consts::TAU * hz * f as f64 / 48000.).sin();
                    let got = out[2 * f] as f64;
                    assert_eq!(out[2 * f + 1], -out[2 * f]);
                    sig += ideal * ideal;
                    err += (got - ideal) * (got - ideal);
                }
                let snr = 10. * (sig / err).log10();
                eprintln!("resample {rate} Hz -> 48 kHz, {hz} Hz tone: {snr:.1} dB");
                assert!(snr > 80., "{rate} Hz source, {hz} Hz tone: {snr:.1} dB");
            }
        }
    }
}
