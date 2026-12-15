// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Dynamic memory envelope (VVF-DME-001, phases D1 and D2: CPU only).
//!
//! An [`Envelope`] is a ledger of the memory a decode holds, by
//! [`Class`]. Work takes [`Lease`]s at brick or window granularity, never per
//! pixel. A [`Governor`] thread watches the host (`/proc/meminfo`,
//! `/proc/pressure/memory`, the process's own cgroup v2 limits, `VmRSS`) and
//! moves the envelope's target:
//!
//! - It contracts at once when the host has less to give. It never takes
//!   memory back from a live lease: the excess is reported as contraction
//!   debt.
//! - It expands by at most one step (256 MiB), and only after the host has
//!   stayed green for the stability interval (10 s).
//!
//! This module only reads host state. It changes no host memory, thermal or
//! power setting, and it needs no privilege. Telemetry the host does not
//! offer is `None`, never zero.
//!
//! Admission rule (§5.2):
//! `committed + reserved + uncertainty + request ≤ target`.
//! - Mandatory work (the frames due now) is always admitted, and counted
//!   when it overshoots.
//! - Optional work (anticipation) is admitted only under the rule, and only
//!   while the host is green or amber.
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const KIB: u64 = 1 << 10;
pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// What a lease holds memory for (§5.1). No class is left out to make a
/// target look met: memory the ledger cannot see is `uncertainty`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Coded bytes and indexes.
    Input,
    /// CPU entropy and reconstruction state (a brick's decoder or scene).
    CpuState,
    GpuState,
    GpuStaging,
    SharedReconstruction,
    /// Reconstructed tile and output frames waiting for their consumer.
    Frames,
    /// Presentation and output queues.
    Output,
    Verification,
    Scratch,
    /// Allocator retention and fragmentation, where measured.
    Retention,
    Driver,
    /// Emergency and recovery reserve.
    Reserve,
}

impl Class {
    pub const COUNT: usize = 12;
    pub const ALL: [Class; Class::COUNT] = [
        Class::Input,
        Class::CpuState,
        Class::GpuState,
        Class::GpuStaging,
        Class::SharedReconstruction,
        Class::Frames,
        Class::Output,
        Class::Verification,
        Class::Scratch,
        Class::Retention,
        Class::Driver,
        Class::Reserve,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Class::Input => "input",
            Class::CpuState => "cpu_state",
            Class::GpuState => "gpu_state",
            Class::GpuStaging => "gpu_staging",
            Class::SharedReconstruction => "shared_recon",
            Class::Frames => "frames",
            Class::Output => "output",
            Class::Verification => "verify",
            Class::Scratch => "scratch",
            Class::Retention => "retention",
            Class::Driver => "driver",
            Class::Reserve => "reserve",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Host memory pressure (§11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    /// Qualified expansion allowed.
    Green,
    /// Growth frozen.
    Amber,
    /// Optional admissions refused; the target contracts.
    Red,
    /// As red; the caller should also suspend optional work.
    Critical,
}

impl Pressure {
    pub fn name(self) -> &'static str {
        match self {
            Pressure::Green => "green",
            Pressure::Amber => "amber",
            Pressure::Red => "red",
            Pressure::Critical => "critical",
        }
    }
}

// ---------------------------------------------------------------------------
// Host observation (DME-H)
// ---------------------------------------------------------------------------

/// One reading of the host. `None`: the host does not offer it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostSnapshot {
    pub mem_total: Option<u64>,
    pub mem_available: Option<u64>,
    pub swap_total: Option<u64>,
    pub swap_free: Option<u64>,
    /// `/proc/pressure/memory` `some avg10`, percent.
    pub psi_some_avg10: Option<f64>,
    /// `/proc/pressure/memory` `full avg10`, percent.
    pub psi_full_avg10: Option<f64>,
    /// Tightest `memory.max` over this process's cgroup and its ancestors.
    pub cgroup_max: Option<u64>,
    /// Tightest `memory.high` over this process's cgroup and its ancestors.
    pub cgroup_high: Option<u64>,
    /// `memory.current` of the cgroup that set the tightest limit.
    pub cgroup_current: Option<u64>,
    /// This process's resident set (`VmRSS`).
    pub rss: Option<u64>,
}

impl HostSnapshot {
    /// Reads the host now (Linux; every field is `None` elsewhere).
    pub fn observe() -> Self {
        let read = |path: &str| std::fs::read_to_string(path).ok();
        let mut snapshot = HostSnapshot::default();
        if let Some(text) = read("/proc/meminfo") {
            snapshot.mem_total = meminfo_field(&text, "MemTotal:");
            snapshot.mem_available = meminfo_field(&text, "MemAvailable:");
            snapshot.swap_total = meminfo_field(&text, "SwapTotal:");
            snapshot.swap_free = meminfo_field(&text, "SwapFree:");
        }
        if let Some(text) = read("/proc/pressure/memory") {
            (snapshot.psi_some_avg10, snapshot.psi_full_avg10) = parse_psi(&text);
        }
        if let Some(text) = read("/proc/self/status") {
            snapshot.rss = meminfo_field(&text, "VmRSS:");
        }
        if let Some(path) = read("/proc/self/cgroup").and_then(|text| cgroup_path(&text)) {
            let limits = cgroup_limits(&path, |dir, name| read(&format!("{dir}/{name}")));
            snapshot.cgroup_max = limits.max;
            snapshot.cgroup_high = limits.high;
            snapshot.cgroup_current = limits.current;
        }
        snapshot
    }

    /// The cgroup's tightest limit (`high` or `max`), if one is set.
    pub fn cgroup_limit(&self) -> Option<u64> {
        min_option(self.cgroup_max, self.cgroup_high)
    }

    /// Bytes the cgroup still allows before its tightest limit.
    pub fn cgroup_room(&self) -> Option<u64> {
        Some(
            self.cgroup_limit()?
                .saturating_sub(self.cgroup_current.unwrap_or(0)),
        )
    }

    /// What the host can still give: `MemAvailable`, capped by the cgroup's
    /// room.
    pub fn available(&self) -> Option<u64> {
        match (self.mem_available, self.cgroup_room()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// A `Key:   N kB` line of `/proc/meminfo` or `/proc/PID/status`, in bytes.
pub fn meminfo_field(text: &str, key: &str) -> Option<u64> {
    let rest = text.lines().find_map(|line| line.strip_prefix(key))?;
    let rest = rest.trim();
    let (number, unit) = rest.split_once(' ').unwrap_or((rest, ""));
    let value: u64 = number.trim().parse().ok()?;
    match unit.trim() {
        "kB" => value.checked_mul(KIB),
        "" => Some(value),
        _ => None,
    }
}

/// `some avg10` and `full avg10` of a PSI file.
pub fn parse_psi(text: &str) -> (Option<f64>, Option<f64>) {
    let field = |kind: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(kind))
            .and_then(|rest| {
                rest.split_whitespace()
                    .find_map(|pair| pair.strip_prefix("avg10="))
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0)
            })
    };
    (field("some "), field("full "))
}

/// The cgroup v2 directory of `/proc/self/cgroup` (`0::/path`).
pub fn cgroup_path(text: &str) -> Option<String> {
    let path = text.lines().find_map(|line| line.strip_prefix("0::"))?;
    Some(
        format!("/sys/fs/cgroup{}", path.trim())
            .trim_end_matches('/')
            .to_string(),
    )
}

#[derive(Debug, Default, PartialEq)]
pub struct CgroupLimits {
    pub max: Option<u64>,
    pub high: Option<u64>,
    pub current: Option<u64>,
}

/// The tightest `memory.max` and `memory.high` from `dir` up to the cgroup
/// root, with the `memory.current` of the cgroup that set the tightest one.
/// `read(dir, file)` returns a file's text; `max` means unlimited.
pub fn cgroup_limits(dir: &str, read: impl Fn(&str, &str) -> Option<String>) -> CgroupLimits {
    let value =
        |dir: &str, name: &str| read(dir, name).and_then(|text| text.trim().parse::<u64>().ok());
    let mut limits = CgroupLimits::default();
    let mut tightest: Option<u64> = None;
    let mut at = dir.to_string();
    loop {
        let (max, high) = (value(&at, "memory.max"), value(&at, "memory.high"));
        limits.max = min_option(limits.max, max);
        limits.high = min_option(limits.high, high);
        if let Some(limit) = min_option(max, high) {
            if tightest.is_none_or(|t| limit < t) {
                tightest = Some(limit);
                limits.current = value(&at, "memory.current");
            }
        }
        match at.rfind('/') {
            Some(cut) if at[..cut].len() >= "/sys/fs/cgroup".len() => at.truncate(cut),
            _ => break,
        }
    }
    limits
}

fn min_option(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

// ---------------------------------------------------------------------------
// Budget calculation (DME-B)
// ---------------------------------------------------------------------------

/// Envelope policy. The defaults are the directive's initial experimental
/// parameters (§5.5, §6, §11), not tuned production values.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// The user's maximum: the target never exceeds it.
    pub ceiling: u64,
    /// Where the target starts (capped by the host).
    pub start: u64,
    /// Start at what the host can give (up to the ceiling) when the first
    /// reading is green, instead of at `start`. Growth after that still
    /// waits for `stable` of green. (Deviation from §11's "expand only after
    /// sustained evidence", measured in D2: starting at 1 GiB, a 15 s 4K
    /// decode never grew past 1.3 GB and missed the 2 GiB frontier.)
    pub start_from_host: bool,
    /// Host reserve: at least this many bytes ...
    pub reserve_min: u64,
    /// ... and at least this share of physical memory, in permille.
    pub reserve_permille: u64,
    /// A stricter user reserve (only ever raises the reserve).
    pub reserve_user: u64,
    /// Largest single expansion.
    pub step: u64,
    /// Time the host must stay green before each expansion.
    pub stable: Duration,
    /// Pressure observation period.
    pub sample: Duration,
    /// Budget reassessment period.
    pub reassess: Duration,
    /// PSI `some avg10` (percent) at which the host turns amber / red.
    pub psi_amber: f64,
    pub psi_red: f64,
    /// PSI `full avg10` (percent) at which the host is critical.
    pub psi_critical: f64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            ceiling: 3 * GIB,
            start: GIB,
            start_from_host: true,
            reserve_min: GIB,
            reserve_permille: 150,
            reserve_user: 0,
            step: 256 * MIB,
            stable: Duration::from_secs(10),
            sample: Duration::from_millis(250),
            reassess: Duration::from_secs(1),
            psi_amber: 1.0,
            psi_red: 10.0,
            psi_critical: 10.0,
        }
    }
}

impl Policy {
    /// A fixed tier of the memory ladder (§6): the target is `bytes`
    /// whenever the host can give it.
    pub fn fixed(bytes: u64) -> Self {
        Self {
            ceiling: bytes,
            start: bytes,
            start_from_host: false,
            ..Self::default()
        }
    }

    /// Bytes kept free for the host: max(1 GiB, 15% of RAM, user reserve).
    pub fn reserve(&self, mem_total: Option<u64>) -> u64 {
        let share = mem_total
            .map(|total| total / 1000 * self.reserve_permille)
            .unwrap_or(0);
        self.reserve_min.max(share).max(self.reserve_user)
    }

    /// Room kept below a cgroup limit: an eighth of the limit, at most
    /// the host reserve. (The host reserve itself applies to `MemAvailable`;
    /// a cgroup is its own, smaller host.)
    pub fn cgroup_margin(&self, host: &HostSnapshot) -> Option<u64> {
        Some((host.cgroup_limit()? / 8).min(self.reserve(host.mem_total)))
    }

    /// Pressure from one host reading.
    pub fn pressure(&self, host: &HostSnapshot) -> Pressure {
        let mut state = Pressure::Green;
        let mut raise = |p: Pressure| state = state.max(p);
        let mut check = |available: u64, reserve: u64, amber: u64| {
            if available < reserve / 2 {
                raise(Pressure::Critical);
            } else if available < reserve {
                raise(Pressure::Red);
            } else if available < reserve.saturating_add(amber) {
                raise(Pressure::Amber);
            }
        };
        if let Some(available) = host.mem_available {
            check(available, self.reserve(host.mem_total), self.step);
        }
        if let (Some(room), Some(margin)) = (host.cgroup_room(), self.cgroup_margin(host)) {
            check(room, margin, margin);
        }
        if host.psi_full_avg10.is_some_and(|v| v >= self.psi_critical) {
            raise(Pressure::Critical);
        }
        match host.psi_some_avg10 {
            Some(v) if v >= self.psi_red => raise(Pressure::Red),
            Some(v) if v >= self.psi_amber => raise(Pressure::Amber),
            _ => (),
        }
        state
    }

    /// The most the envelope may hold now (§5.4): what it already holds plus
    /// what the host can give above its reserve, within the ceiling.
    /// Unobservable hosts get the start value.
    pub fn admissible(&self, host: &HostSnapshot, held: u64) -> u64 {
        let reserve = self.reserve(host.mem_total);
        let system = host.mem_available.map(|a| a.saturating_sub(reserve));
        let cgroup = host
            .cgroup_room()
            .zip(self.cgroup_margin(host))
            .map(|(room, margin)| room.saturating_sub(margin));
        min_option(system, cgroup)
            .map(|room| held.saturating_add(room))
            .unwrap_or(self.start)
            .min(self.ceiling)
    }
}

/// The target's state machine, separate from the clock and the host so it
/// can be tested (DME-B with the §10.4 stability rules).
#[derive(Clone, Debug)]
pub struct Controller {
    pub policy: Policy,
    target: u64,
    /// When the host last left green, or the target last grew.
    settled_at: Duration,
    pressure: Pressure,
}

impl Controller {
    /// The first target, from a first reading.
    pub fn new(policy: Policy, host: &HostSnapshot, now: Duration) -> Self {
        let pressure = policy.pressure(host);
        let admissible = policy.admissible(host, 0);
        let target = if policy.start_from_host && pressure == Pressure::Green {
            admissible
        } else {
            policy.start.min(admissible)
        };
        Self {
            policy,
            target,
            settled_at: now,
            pressure,
        }
    }

    pub fn target(&self) -> u64 {
        self.target
    }

    pub fn pressure(&self) -> Pressure {
        self.pressure
    }

    /// Reassesses the target from a reading taken at `now`, with `held`
    /// bytes in the ledger. Contraction is immediate; growth is one step at
    /// most, after `stable` of green.
    pub fn step(&mut self, host: &HostSnapshot, held: u64, now: Duration) -> u64 {
        self.pressure = self.policy.pressure(host);
        let admissible = self.policy.admissible(host, held);
        if self.pressure != Pressure::Green {
            self.settled_at = now;
        }
        if admissible < self.target {
            self.target = admissible;
        } else if self.pressure == Pressure::Green
            && admissible > self.target
            && now.saturating_sub(self.settled_at) >= self.policy.stable
        {
            self.target = admissible.min(self.target.saturating_add(self.policy.step));
            self.settled_at = now;
        }
        self.target
    }

    /// Pressure from a light reading between reassessments; the target only
    /// moves at `step`, but red and critical show at once.
    pub fn observe(&mut self, host: &HostSnapshot, now: Duration) -> Pressure {
        let pressure = self.policy.pressure(host);
        if pressure != Pressure::Green {
            self.settled_at = now;
        }
        self.pressure = pressure;
        pressure
    }
}

// ---------------------------------------------------------------------------
// Accounting and leases (DME-A, DME-L, DME-R)
// ---------------------------------------------------------------------------

/// The ledger shared by every lease of one decode.
#[derive(Clone)]
pub struct Envelope {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<State>,
    released: Condvar,
}

#[derive(Clone, Debug, Default)]
struct State {
    target: u64,
    pressure: Option<Pressure>,
    committed: [u64; Class::COUNT],
    reserved: [u64; Class::COUNT],
    peak: [u64; Class::COUNT],
    peak_total: u64,
    /// RSS above the ledger and the baseline, last reading and peak.
    uncertainty: u64,
    peak_uncertainty: u64,
    baseline_rss: Option<u64>,
    peak_rss: u64,
    /// The last resident set above the baseline, and its highest value.
    resident: u64,
    resident_high: u64,
    leases: u64,
    optional_admitted: u64,
    optional_denied: u64,
    mandatory: u64,
    mandatory_over: u64,
    /// Contraction debt now, its peak, and when the current debt began.
    debt_peak: u64,
    debt_since: Option<Instant>,
    debt_episodes: u64,
    debt_longest: Duration,
    target_min: Option<u64>,
    target_max: u64,
    pressure_seen: [u64; 4],
    generation: u64,
    /// Resident bytes per ledger byte, as measured (see `observe_rss`);
    /// optional requests are scaled by it before admission.
    calibration: f64,
    calibration_samples: u64,
}

/// Calibration before any measurement. With the measured per-brick state
/// (18 B/px), what the ledger still misses is allocator retention and
/// thread stacks; 1.5× is assumed until the resident set is read.
pub const PRIOR_CALIBRATION: f64 = 1.5;
/// Calibration never exceeds this, so one odd reading cannot stop all
/// anticipation.
pub const MAX_CALIBRATION: f64 = 4.0;
/// Ledger bytes below which a reading does not calibrate.
const CALIBRATION_MIN_LEDGER: u64 = 64 * MIB;

impl State {
    fn committed_total(&self) -> u64 {
        self.committed.iter().sum()
    }
    fn reserved_total(&self) -> u64 {
        self.reserved.iter().sum()
    }
    fn outstanding(&self) -> u64 {
        self.committed_total() + self.reserved_total()
    }
    fn after_change(&mut self) {
        let outstanding = self.outstanding();
        self.peak_total = self.peak_total.max(outstanding);
        for class in 0..Class::COUNT {
            self.peak[class] = self.peak[class].max(self.committed[class] + self.reserved[class]);
        }
        self.track_debt();
    }
    /// What the held work, plus `bytes` more, is expected to occupy. The
    /// larger of the resident set with `bytes` on top, and the ledger with
    /// `bytes` at its calibrated size (work just started that the resident
    /// set does not show yet). The resident set includes memory the
    /// allocator kept from finished work, which new work reuses: it is not
    /// added to the calibrated ledger. Counting it twice shut admission off
    /// for good after the first decode of a long run (2026-12-11 soak).
    fn projected_with(&self, bytes: u64) -> u64 {
        let ledger = self.outstanding().saturating_add(bytes);
        let calibrated = (ledger as f64 * self.calibration).min(u64::MAX as f64) as u64;
        self.resident
            .saturating_add(bytes)
            .max(calibrated)
            .max(ledger)
    }
    fn projected(&self) -> u64 {
        self.projected_with(0)
    }
    fn debt(&self) -> u64 {
        (self.outstanding() + self.uncertainty).saturating_sub(self.target)
    }
    fn track_debt(&mut self) {
        let debt = self.debt();
        self.debt_peak = self.debt_peak.max(debt);
        match (debt > 0, self.debt_since) {
            (true, None) => {
                self.debt_since = Some(Instant::now());
                self.debt_episodes += 1;
            }
            (false, Some(since)) => {
                self.debt_longest = self.debt_longest.max(since.elapsed());
                self.debt_since = None;
            }
            _ => (),
        }
    }
}

impl Envelope {
    /// An envelope with a fixed target and no governor.
    pub fn new(target: u64) -> Self {
        let state = State {
            target,
            target_min: Some(target),
            target_max: target,
            baseline_rss: HostSnapshot::observe().rss,
            calibration: PRIOR_CALIBRATION,
            ..State::default()
        };
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(state),
                released: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Admits optional work (anticipation) of `bytes`, or refuses it: the
    /// host is red or critical, or the work does not fit under the target.
    /// The request is checked at its calibrated size (`bytes` × measured
    /// resident bytes per ledger byte), because the memory a ledger misses
    /// only shows in the resident set after the work has started; the lease
    /// itself holds `bytes`. Work already held counts at its calibrated size
    /// too until the resident set shows it. A refused request leaves the
    /// ledger unchanged.
    pub fn try_lease(&self, class: Class, bytes: u64) -> Option<Lease> {
        let mut state = self.lock();
        let fits = state.projected_with(bytes) <= state.target;
        let calm = state.pressure.is_none_or(|p| p <= Pressure::Amber);
        if !(fits && calm) {
            state.optional_denied += 1;
            return None;
        }
        state.optional_admitted += 1;
        Some(Self::grant(self, &mut state, class, bytes))
    }

    /// Admits mandatory work (the frames due now): always granted, and
    /// counted when it overshoots the target. Overshoot shows as debt.
    pub fn lease(&self, class: Class, bytes: u64) -> Lease {
        let mut state = self.lock();
        state.mandatory += 1;
        if state
            .outstanding()
            .saturating_add(state.uncertainty)
            .saturating_add(bytes)
            > state.target
        {
            state.mandatory_over += 1;
        }
        Self::grant(self, &mut state, class, bytes)
    }

    fn grant(&self, state: &mut State, class: Class, bytes: u64) -> Lease {
        state.reserved[class.index()] = state.reserved[class.index()].saturating_add(bytes);
        state.leases += 1;
        state.generation += 1;
        let generation = state.generation;
        state.after_change();
        Lease {
            envelope: self.clone(),
            class,
            bytes,
            committed: false,
            generation,
        }
    }

    /// Bytes the ledger holds (committed and reserved).
    pub fn outstanding(&self) -> u64 {
        self.lock().outstanding()
    }

    /// What this process holds of the host's memory: the ledger or its
    /// resident set above the baseline, whichever is larger. The governor
    /// adds the host's free room to it: memory the process already occupies
    /// is missing from `MemAvailable`, and is its own to reuse.
    pub fn held(&self) -> u64 {
        let state = self.lock();
        state.outstanding().max(state.resident)
    }

    pub fn target(&self) -> u64 {
        self.lock().target
    }

    /// Room for optional work now (0 under red or critical pressure).
    pub fn room(&self) -> u64 {
        let state = self.lock();
        if state.pressure.is_some_and(|p| p > Pressure::Amber) {
            return 0;
        }
        state.target.saturating_sub(state.projected())
    }

    pub fn pressure(&self) -> Option<Pressure> {
        self.lock().pressure
    }

    /// Moves the target (the governor). Live leases are never revoked: the
    /// part of them above the new target is contraction debt (§11.1).
    pub fn set_target(&self, target: u64, pressure: Pressure) {
        let mut state = self.lock();
        state.target = target;
        if state.pressure.is_none() {
            // The first governed target replaces the placeholder range.
            (state.target_min, state.target_max) = (Some(target), target);
        }
        state.target_min = Some(state.target_min.map_or(target, |m| m.min(target)));
        state.target_max = state.target_max.max(target);
        if state.pressure != Some(pressure) {
            state.pressure_seen[pressure as usize] += 1;
        }
        state.pressure = Some(pressure);
        state.track_debt();
    }

    /// Records the process's resident set: whatever exceeds the ledger and
    /// the start-up baseline is uncertainty, and counts against the target.
    pub fn observe_rss(&self, rss: u64) {
        let mut state = self.lock();
        state.peak_rss = state.peak_rss.max(rss);
        let ledger = state.committed_total() + state.reserved_total();
        let base = state.baseline_rss.unwrap_or(0);
        let resident = rss.saturating_sub(base);
        state.uncertainty = resident.saturating_sub(ledger);
        state.peak_uncertainty = state.peak_uncertainty.max(state.uncertainty);
        state.resident = resident;
        let at_high = resident.saturating_mul(50) >= state.resident_high.saturating_mul(49);
        state.resident_high = state.resident_high.max(resident);
        // Calibrate on readings where the ledger is a material part of the
        // resident set and the resident set is at its high-water mark (new
        // memory). Below it, part of the resident set is memory retained
        // from finished work, which would read as a ratio that only grows.
        // The largest ratio seen is kept.
        if at_high && ledger >= CALIBRATION_MIN_LEDGER && ledger.saturating_mul(4) >= resident {
            let ratio = (resident as f64 / ledger as f64).clamp(1.0, MAX_CALIBRATION);
            state.calibration = if state.calibration_samples == 0 {
                ratio
            } else {
                state.calibration.max(ratio)
            };
            state.calibration_samples += 1;
        }
        state.track_debt();
    }

    /// Sets the calibration used until the resident set has been read (the
    /// default is [`PRIOR_CALIBRATION`]). A ledger of exact allocations, such
    /// as a playback buffer's frames, can start at 1.
    pub fn set_prior_calibration(&self, calibration: f64) {
        let mut state = self.lock();
        if state.calibration_samples == 0 && calibration.is_finite() {
            state.calibration = calibration.clamp(1.0, MAX_CALIBRATION);
        }
    }

    /// Waits up to `timeout` for any lease to be released.
    pub fn wait_release(&self, timeout: Duration) {
        let state = self.lock();
        let _ = self.inner.released.wait_timeout(state, timeout);
    }

    pub fn report(&self) -> Report {
        let mut state = self.lock();
        state.track_debt();
        let debt_longest = match state.debt_since {
            Some(since) => state.debt_longest.max(since.elapsed()),
            None => state.debt_longest,
        };
        Report {
            target: state.target,
            target_min: state.target_min.unwrap_or(state.target),
            target_max: state.target_max,
            outstanding: state.outstanding(),
            peak_total: state.peak_total,
            peak: state.peak,
            uncertainty: state.uncertainty,
            peak_uncertainty: state.peak_uncertainty,
            baseline_rss: state.baseline_rss,
            peak_rss: state.peak_rss,
            leases: state.leases,
            optional_admitted: state.optional_admitted,
            optional_denied: state.optional_denied,
            mandatory: state.mandatory,
            mandatory_over: state.mandatory_over,
            debt: state.debt(),
            debt_peak: state.debt_peak,
            debt_episodes: state.debt_episodes,
            debt_longest,
            pressure: state.pressure,
            pressure_seen: state.pressure_seen,
            calibration: state.calibration,
            calibration_samples: state.calibration_samples,
        }
    }
}

/// Memory held for one piece of work. Dropping it releases the memory, also
/// on error, cancellation or panic, so no lease is orphaned.
pub struct Lease {
    envelope: Envelope,
    class: Class,
    bytes: u64,
    committed: bool,
    generation: u64,
}

impl Lease {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn class(&self) -> Class {
        self.class
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The work has allocated: its bytes move from reserved to committed.
    pub fn commit(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self.envelope.lock();
        let i = self.class.index();
        state.reserved[i] = state.reserved[i].saturating_sub(self.bytes);
        state.committed[i] = state.committed[i].saturating_add(self.bytes);
        self.committed = true;
        state.after_change();
    }

    /// Records the size the work really has (after parsing, say). Memory
    /// that already exists is never refused: growth past the target shows as
    /// debt. The lease is committed afterwards.
    pub fn resize(&mut self, bytes: u64) {
        let mut state = self.envelope.lock();
        let i = self.class.index();
        let slot = if self.committed {
            &mut state.committed[i]
        } else {
            &mut state.reserved[i]
        };
        *slot = slot.saturating_sub(self.bytes);
        state.committed[i] = state.committed[i].saturating_add(bytes);
        self.bytes = bytes;
        self.committed = true;
        state.after_change();
    }

    /// Splits `bytes` off into a new lease of `class` (a window lease into
    /// its bricks' leases). Takes at most what this lease holds.
    pub fn split(&mut self, class: Class, bytes: u64) -> Lease {
        let bytes = bytes.min(self.bytes);
        let mut state = self.envelope.lock();
        let (from, to) = (self.class.index(), class.index());
        if self.committed {
            state.committed[from] -= bytes;
            state.committed[to] += bytes;
        } else {
            state.reserved[from] -= bytes;
            state.reserved[to] += bytes;
        }
        self.bytes -= bytes;
        state.leases += 1;
        state.generation += 1;
        let generation = state.generation;
        state.after_change();
        Lease {
            envelope: self.envelope.clone(),
            class,
            bytes,
            committed: self.committed,
            generation,
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.envelope.lock();
        let i = self.class.index();
        if self.committed {
            state.committed[i] = state.committed[i].saturating_sub(self.bytes);
        } else {
            state.reserved[i] = state.reserved[i].saturating_sub(self.bytes);
        }
        state.after_change();
        drop(state);
        self.envelope.inner.released.notify_all();
    }
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lease")
            .field("class", &self.class)
            .field("bytes", &self.bytes)
            .field("committed", &self.committed)
            .field("generation", &self.generation)
            .finish()
    }
}

/// End-of-run accounting (machine-readable as one `key=value` line).
#[derive(Clone, Debug)]
pub struct Report {
    pub target: u64,
    pub target_min: u64,
    pub target_max: u64,
    pub outstanding: u64,
    pub peak_total: u64,
    pub peak: [u64; Class::COUNT],
    pub uncertainty: u64,
    pub peak_uncertainty: u64,
    pub baseline_rss: Option<u64>,
    pub peak_rss: u64,
    pub leases: u64,
    pub optional_admitted: u64,
    pub optional_denied: u64,
    pub mandatory: u64,
    pub mandatory_over: u64,
    pub debt: u64,
    pub debt_peak: u64,
    pub debt_episodes: u64,
    pub debt_longest: Duration,
    pub pressure: Option<Pressure>,
    pub pressure_seen: [u64; 4],
    pub calibration: f64,
    pub calibration_samples: u64,
}

impl Report {
    /// The ledger peak of one class.
    pub fn peak_of(&self, class: Class) -> u64 {
        self.peak[class.index()]
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let opt = |v: Option<u64>| v.map_or("unknown".to_string(), |v| v.to_string());
        write!(
            f,
            "dme target={} target_min={} target_max={} ledger_peak={} outstanding_end={} \
             uncertainty_peak={} baseline_rss={} rss_peak={} leases={} optional_admitted={} \
             optional_denied={} mandatory={} mandatory_over={} debt_end={} debt_peak={} \
             debt_episodes={} debt_longest_ms={} pressure={} pressure_changes=g{}/a{}/r{}/c{} \
             calibration={:.2} calibration_samples={}",
            self.target,
            self.target_min,
            self.target_max,
            self.peak_total,
            self.outstanding,
            self.peak_uncertainty,
            opt(self.baseline_rss),
            self.peak_rss,
            self.leases,
            self.optional_admitted,
            self.optional_denied,
            self.mandatory,
            self.mandatory_over,
            self.debt,
            self.debt_peak,
            self.debt_episodes,
            self.debt_longest.as_millis(),
            self.pressure.map_or("unobserved", Pressure::name),
            self.pressure_seen[0],
            self.pressure_seen[1],
            self.pressure_seen[2],
            self.pressure_seen[3],
            self.calibration,
            self.calibration_samples,
        )?;
        for class in Class::ALL {
            let peak = self.peak[class.index()];
            if peak > 0 {
                write!(f, " peak_{}={}", class.name(), peak)?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Governor thread
// ---------------------------------------------------------------------------

/// Watches the host and moves an envelope's target until dropped. Each
/// reassessment can be logged as one text line (§17 telemetry).
pub struct Governor {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Governor {
    /// Starts governing `envelope` under `policy`: sets the first target at
    /// once, then observes every `policy.sample` and reassesses every
    /// `policy.reassess`. `log` receives one line per reassessment.
    pub fn start(
        envelope: Envelope,
        policy: Policy,
        mut log: Option<Box<dyn std::io::Write + Send>>,
    ) -> Self {
        let clock = Instant::now();
        let host = HostSnapshot::observe();
        let mut controller = Controller::new(policy, &host, Duration::ZERO);
        envelope.set_target(controller.target(), controller.pressure());
        if let Some(rss) = host.rss {
            envelope.observe_rss(rss);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("vvf-dme".into())
                .spawn(move || {
                    let mut last_reassess = Duration::ZERO;
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::park_timeout(policy.sample);
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let now = clock.elapsed();
                        let host = HostSnapshot::observe();
                        if let Some(rss) = host.rss {
                            envelope.observe_rss(rss);
                        }
                        if now.saturating_sub(last_reassess) >= policy.reassess {
                            last_reassess = now;
                            let held = envelope.held();
                            let target = controller.step(&host, held, now);
                            envelope.set_target(target, controller.pressure());
                            if let Some(log) = log.as_mut() {
                                let r = envelope.report();
                                let opt = |v: Option<u64>| v.map_or(-1i64, |v| v as i64);
                                let _ = writeln!(
                                    log,
                                    "{:.3} target={} held={} uncertainty={} debt={} pressure={} \
                                     mem_available={} psi_some10={} psi_full10={} rss={}",
                                    now.as_secs_f64(),
                                    target,
                                    held,
                                    r.uncertainty,
                                    r.debt,
                                    controller.pressure().name(),
                                    opt(host.mem_available),
                                    host.psi_some_avg10.unwrap_or(-1.0),
                                    host.psi_full_avg10.unwrap_or(-1.0),
                                    opt(host.rss),
                                );
                            }
                        } else {
                            let pressure = controller.observe(&host, now);
                            if pressure > Pressure::Amber {
                                // Red and critical stop optional admissions now.
                                envelope.set_target(controller.target(), pressure);
                            }
                        }
                    }
                })
                .ok()
        };
        Self { stop, thread }
    }
}

impl Drop for Governor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// Parses `N`, `NKiB`, `NMiB` or `NGiB` (also `K`/`M`/`G`) into bytes.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let scale = match unit {
        "" => 1,
        "K" | "KiB" => KIB,
        "M" | "MiB" => MIB,
        "G" | "GiB" => GIB,
        _ => return None,
    };
    digits.parse::<u64>().ok()?.checked_mul(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An envelope whose ledger is taken as exact (calibration 1).
    fn exact(target: u64) -> Envelope {
        let envelope = Envelope::new(target);
        envelope.lock().calibration = 1.0;
        envelope
    }

    #[test]
    fn optional_requests_are_checked_at_their_measured_size() {
        let envelope = Envelope::new(1000 * MIB);
        envelope.lock().baseline_rss = Some(0);
        envelope.lock().calibration = 2.0;
        // Before any reading, the prior (here 2×) applies: 600 MiB reads as 1200.
        assert!(envelope.try_lease(Class::CpuState, 600 * MIB).is_none());
        let held = envelope.try_lease(Class::CpuState, 200 * MIB).unwrap();
        // Held work counts at 2× too before the resident set shows it:
        // 400 + 2 × 350 > 1000.
        assert!(envelope.try_lease(Class::CpuState, 350 * MIB).is_none());
        assert_eq!(envelope.room(), 600 * MIB);
        // Resident memory is 1.5× the ledger: the calibration follows it.
        envelope.observe_rss(300 * MIB);
        let report = envelope.report();
        assert!((report.calibration - 1.5).abs() < 1e-9, "{report}");
        // 300 resident (200 + 100 uncertainty) + 400 × 1.5 = 900 fits.
        assert!(envelope.try_lease(Class::CpuState, 400 * MIB).is_some());
        drop(held);
        // A small ledger against a large resident set is retention, not a
        // calibration sample.
        envelope.observe_rss(900 * MIB);
        assert!((envelope.report().calibration - 1.5).abs() < 1e-9);
    }

    /// Memory the allocator kept from finished work is reused by new work:
    /// a request is checked against the resident set plus its bytes, not
    /// the resident set plus its calibrated size. A ratio read below the
    /// resident high-water mark does not raise the calibration.
    #[test]
    fn retained_memory_is_reused_not_counted_twice() {
        let envelope = Envelope::new(1000 * MIB);
        envelope.lock().baseline_rss = Some(0);
        let first = envelope.try_lease(Class::CpuState, 300 * MIB).unwrap();
        envelope.observe_rss(600 * MIB);
        assert!((envelope.report().calibration - 2.0).abs() < 1e-9);
        drop(first);
        // 800 MiB stays resident after the work ends.
        envelope.observe_rss(800 * MIB);
        assert_eq!(envelope.held(), 800 * MIB);
        // 800 + 150 fits (150 × 2 = 300 is below what is resident); counting
        // retention and the calibrated request (800 + 300) would not.
        let second = envelope.try_lease(Class::CpuState, 150 * MIB).unwrap();
        assert!(envelope.try_lease(Class::CpuState, 250 * MIB).is_none());
        // Resident 790 (below the 800 high-water) over a 150 ledger reads as
        // 5.3×: retention, not a sample.
        envelope.observe_rss(790 * MIB);
        assert!((envelope.report().calibration - 2.0).abs() < 1e-9);
        drop(second);
    }

    fn host(available: u64) -> HostSnapshot {
        HostSnapshot {
            mem_total: Some(8 * GIB),
            mem_available: Some(available),
            psi_some_avg10: Some(0.0),
            psi_full_avg10: Some(0.0),
            ..HostSnapshot::default()
        }
    }

    #[test]
    fn host_files_parse() {
        let meminfo = "MemTotal:        7724544 kB\nMemFree:  1 kB\nMemAvailable:    3864576 kB\n";
        assert_eq!(meminfo_field(meminfo, "MemTotal:"), Some(7_724_544 * KIB));
        assert_eq!(
            meminfo_field(meminfo, "MemAvailable:"),
            Some(3_864_576 * KIB)
        );
        assert_eq!(meminfo_field(meminfo, "SwapFree:"), None);
        let psi = "some avg10=1.50 avg60=0.00 avg300=0.00 total=3\nfull avg10=0.25 avg60=0 avg300=0 total=1\n";
        assert_eq!(parse_psi(psi), (Some(1.5), Some(0.25)));
        assert_eq!(parse_psi("garbage"), (None, None));
        assert_eq!(
            cgroup_path("0::/user.slice/app.scope\n").as_deref(),
            Some("/sys/fs/cgroup/user.slice/app.scope")
        );
        assert_eq!(cgroup_path("0::/\n").as_deref(), Some("/sys/fs/cgroup"));
        assert_eq!(cgroup_path("1:name=systemd:/x\n"), None);
    }

    #[test]
    fn the_tightest_cgroup_limit_wins_and_max_means_unlimited() {
        let files = |dir: &str, name: &str| -> Option<String> {
            Some(
                match (dir, name) {
                    ("/sys/fs/cgroup/a/b", "memory.max") => "max",
                    ("/sys/fs/cgroup/a/b", "memory.high") => "3000",
                    ("/sys/fs/cgroup/a/b", "memory.current") => "1000",
                    ("/sys/fs/cgroup/a", "memory.max") => "2000",
                    ("/sys/fs/cgroup/a", "memory.high") => "max",
                    ("/sys/fs/cgroup/a", "memory.current") => "1500",
                    _ => return None,
                }
                .to_string(),
            )
        };
        let limits = cgroup_limits("/sys/fs/cgroup/a/b", files);
        assert_eq!(
            limits,
            CgroupLimits {
                max: Some(2000),
                high: Some(3000),
                current: Some(1500)
            }
        );
        let snapshot = HostSnapshot {
            mem_available: Some(10_000),
            cgroup_max: limits.max,
            cgroup_high: limits.high,
            cgroup_current: limits.current,
            ..HostSnapshot::default()
        };
        assert_eq!(snapshot.cgroup_room(), Some(500));
        assert_eq!(snapshot.available(), Some(500));
        assert_eq!(
            cgroup_limits("/sys/fs/cgroup/x", |_, _| None),
            CgroupLimits::default()
        );
    }

    #[test]
    fn reserve_is_the_larger_of_one_gib_and_fifteen_percent() {
        let policy = Policy::default();
        assert_eq!(policy.reserve(Some(4 * GIB)), GIB);
        assert_eq!(policy.reserve(Some(16 * GIB)), 16 * GIB / 1000 * 150);
        assert_eq!(policy.reserve(None), GIB);
        let strict = Policy {
            reserve_user: 3 * GIB,
            ..policy
        };
        assert_eq!(strict.reserve(Some(16 * GIB)), 3 * GIB);
    }

    #[test]
    fn pressure_follows_available_memory_and_psi() {
        let policy = Policy::default();
        let reserve = policy.reserve(Some(8 * GIB));
        assert_eq!(policy.pressure(&host(4 * GIB)), Pressure::Green);
        assert_eq!(policy.pressure(&host(reserve + 100 * MIB)), Pressure::Amber);
        assert_eq!(policy.pressure(&host(reserve - 1)), Pressure::Red);
        assert_eq!(policy.pressure(&host(reserve / 2 - 1)), Pressure::Critical);
        let psi = HostSnapshot {
            psi_some_avg10: Some(12.0),
            ..host(4 * GIB)
        };
        assert_eq!(policy.pressure(&psi), Pressure::Red);
        let full = HostSnapshot {
            psi_full_avg10: Some(20.0),
            ..host(4 * GIB)
        };
        assert_eq!(policy.pressure(&full), Pressure::Critical);
        // No telemetry: nothing to react to, not zero memory.
        assert_eq!(policy.pressure(&HostSnapshot::default()), Pressure::Green);
    }

    #[test]
    fn a_cgroup_limit_bounds_the_target_with_its_own_margin() {
        let policy = Policy::default();
        let boxed = HostSnapshot {
            cgroup_high: Some(800 * MIB),
            cgroup_current: Some(200 * MIB),
            ..host(6 * GIB)
        };
        // Room 600 MiB, margin 100 MiB (an eighth of the limit).
        assert_eq!(policy.admissible(&boxed, 150 * MIB), 650 * MIB);
        assert_eq!(policy.pressure(&boxed), Pressure::Green);
        let full = HostSnapshot {
            cgroup_current: Some(760 * MIB),
            ..boxed
        };
        assert_eq!(policy.pressure(&full), Pressure::Critical);
        assert_eq!(policy.admissible(&full, 150 * MIB), 150 * MIB);
    }

    #[test]
    fn the_target_contracts_at_once_and_grows_one_step_after_ten_green_seconds() {
        let policy = Policy {
            start_from_host: false,
            ..Policy::default()
        };
        let reserve = policy.reserve(Some(8 * GIB));
        let s = Duration::from_secs;
        let mut c = Controller::new(policy, &host(6 * GIB), s(0));
        assert_eq!(c.target(), GIB, "starts at the start value");
        // Plenty of memory, but growth waits for 10 s of green.
        assert_eq!(c.step(&host(6 * GIB), 0, s(5)), GIB);
        assert_eq!(c.step(&host(6 * GIB), 0, s(10)), GIB + 256 * MIB);
        assert_eq!(c.step(&host(6 * GIB), 0, s(11)), GIB + 256 * MIB);
        assert_eq!(c.step(&host(6 * GIB), 0, s(20)), GIB + 512 * MIB);
        // The host shrinks: contraction is immediate, to held + room.
        let tight = reserve + 300 * MIB;
        assert_eq!(c.step(&host(tight), 200 * MIB, s(21)), 500 * MIB);
        assert_eq!(c.pressure(), Pressure::Green);
        // Amber resets the stability clock.
        c.observe(&host(reserve + 10 * MIB), s(25));
        assert_eq!(c.step(&host(6 * GIB), 0, s(34)), 500 * MIB);
        assert_eq!(c.step(&host(6 * GIB), 0, s(35)), 756 * MIB);
        // Never above the ceiling.
        let mut c = Controller::new(Policy::fixed(768 * MIB), &host(6 * GIB), s(0));
        assert_eq!(c.target(), 768 * MIB);
        assert_eq!(c.step(&host(6 * GIB), 0, s(100)), 768 * MIB);
        // A fixed tier the host cannot give is capped by the host.
        let c = Controller::new(Policy::fixed(3 * GIB), &host(reserve + GIB), s(0));
        assert_eq!(c.target(), GIB);
    }

    #[test]
    fn dynamic_starts_at_what_a_green_host_can_give() {
        let policy = Policy::default();
        let reserve = policy.reserve(Some(8 * GIB));
        let s = Duration::from_secs;
        // Green: the host's room above the reserve, within the ceiling.
        let c = Controller::new(policy, &host(reserve + 2 * GIB), s(0));
        assert_eq!(c.target(), 2 * GIB);
        let c = Controller::new(policy, &host(6 * GIB), s(0));
        assert_eq!(c.target(), policy.ceiling);
        // Not green: the start value, as before.
        let amber = HostSnapshot {
            psi_some_avg10: Some(2.0),
            ..host(reserve + 2 * GIB)
        };
        assert_eq!(Controller::new(policy, &amber, s(0)).target(), GIB);
    }

    #[test]
    fn leases_account_by_class_and_release_on_drop() {
        let envelope = exact(1000);
        let mut a = envelope.lease(Class::Input, 300);
        assert_eq!(envelope.outstanding(), 300);
        a.commit();
        let b = envelope.try_lease(Class::CpuState, 600).expect("fits");
        assert!(
            envelope.try_lease(Class::Frames, 200).is_none(),
            "1100 > 1000"
        );
        assert_eq!(envelope.outstanding(), 900, "a refusal changes nothing");
        drop(b);
        assert_eq!(envelope.outstanding(), 300);
        a.resize(50);
        assert_eq!(envelope.outstanding(), 50);
        drop(a);
        let report = envelope.report();
        assert_eq!(report.outstanding, 0);
        assert_eq!(report.peak_total, 900);
        assert_eq!(report.peak[Class::CpuState.index()], 600);
        assert_eq!((report.optional_admitted, report.optional_denied), (1, 1));
    }

    #[test]
    fn mandatory_work_is_admitted_and_overshoot_is_debt() {
        let envelope = exact(100);
        let a = envelope.lease(Class::CpuState, 150);
        let report = envelope.report();
        assert_eq!((report.mandatory_over, report.debt), (1, 50));
        drop(a);
        assert_eq!(envelope.report().debt, 0);
        assert_eq!(envelope.report().debt_episodes, 1);
    }

    #[test]
    fn contraction_never_revokes_a_lease_and_red_refuses_optional_work() {
        let envelope = exact(1000);
        let held = envelope.lease(Class::CpuState, 800);
        envelope.set_target(500, Pressure::Green);
        let report = envelope.report();
        assert_eq!((report.outstanding, report.debt), (800, 300));
        assert!(envelope.try_lease(Class::Frames, 1).is_none());
        drop(held);
        assert_eq!(envelope.report().debt, 0);
        assert!(envelope.try_lease(Class::Frames, 100).is_some());
        envelope.set_target(1000, Pressure::Red);
        assert_eq!(envelope.room(), 0);
        assert!(envelope.try_lease(Class::Frames, 1).is_none());
        envelope.set_target(1000, Pressure::Amber);
        assert!(
            envelope.try_lease(Class::Frames, 1).is_some(),
            "amber freezes growth only"
        );
    }

    #[test]
    fn split_moves_bytes_between_leases_and_both_release() {
        let envelope = exact(1000);
        let mut window = envelope.try_lease(Class::CpuState, 600).unwrap();
        let mut brick = window.split(Class::Input, 100);
        assert_eq!((window.bytes(), brick.bytes()), (500, 100));
        assert_eq!(envelope.outstanding(), 600);
        brick.resize(250);
        assert_eq!(envelope.outstanding(), 750);
        let report = envelope.report();
        assert_eq!(report.peak[Class::Input.index()], 250);
        drop(window);
        assert_eq!(envelope.outstanding(), 250);
        drop(brick);
        assert_eq!(envelope.outstanding(), 0);
    }

    #[test]
    fn a_panicking_holder_releases_its_lease() {
        let envelope = exact(1000);
        let inner = envelope.clone();
        let result = std::thread::spawn(move || {
            let _lease = inner.lease(Class::Scratch, 400);
            panic!("worker failure");
        })
        .join();
        assert!(result.is_err());
        assert_eq!(envelope.outstanding(), 0);
    }

    #[test]
    fn uncertainty_counts_against_the_target() {
        let envelope = exact(1000);
        {
            let mut state = envelope.lock();
            state.baseline_rss = Some(100);
        }
        let _a = envelope.lease(Class::CpuState, 300);
        envelope.observe_rss(100 + 300 + 500);
        assert_eq!(envelope.report().uncertainty, 500);
        assert_eq!(envelope.room(), 200);
        assert!(envelope.try_lease(Class::Frames, 250).is_none());
    }

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("512MiB"), Some(512 * MIB));
        assert_eq!(parse_size("3G"), Some(3 * GIB));
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("1.5GiB"), None);
        assert_eq!(parse_size("12TB"), None);
    }

    #[test]
    fn a_governor_sets_a_target_and_stops_when_dropped() {
        let envelope = Envelope::new(0);
        let policy = Policy {
            sample: Duration::from_millis(5),
            reassess: Duration::from_millis(10),
            ..Policy::fixed(64 * MIB)
        };
        let governor = Governor::start(envelope.clone(), policy, None);
        std::thread::sleep(Duration::from_millis(40));
        drop(governor);
        let report = envelope.report();
        assert!(report.target <= 64 * MIB);
        assert!(report.pressure.is_some() || HostSnapshot::observe().mem_available.is_none());
    }
}
