//! GBR-E contract version 1. Offline research only.
//!
//! A proposal may name only the gates the canonical decoder already evaluates:
//! constant, linear, piecewise-linear, and raw. Copy, modular arithmetic,
//! dictionaries, and any other family are rejected here. They remain
//! language-extension proposals under VVF-GBR-E-001 §5 R1.
//!
//! This module does not call a provider, open a socket, or write a bitstream.
//! [`contest`] compares complete version-13 file sizes and records decode wall
//! time. [`baseline`] is the deterministic measurement taken before any
//! proposal. [`arrival`] marks a candidate late at its deadline.
//! [`contest_if_in_time`] does not compile that candidate.
//! [`Governor::observe`] keeps the arrival without the samples and without a
//! charge. [`opportunity`] reads a finished baseline and does not request
//! inference. [`piecewise_control`] repeats the plan with piecewise search
//! enabled. [`Harvest`] records when a proposal only repeats the planner.
//! [`Governor`] retains charged contests and refuses a spent budget, a late
//! candidate, a block the planner already emitted, or a block whose programme
//! is already within the samples file. With a purse configured it also refuses
//! a missing quote, a quote above the per-call ceiling, a block total above
//! the per-block ceiling, or a file total above the per-file ceiling.
//! A [`Treasury`] passed into the governor is the global research budget
//! shared by those files. A quote that would pass it is refused, and the
//! refusal is not charged. When that treasury names provider ceilings, a
//! missing name, an unknown name, or a quote past that provider's ceiling
//! is refused the same way. A termination threshold closes the run once
//! spend reaches it. Later quotes are refused and not charged.
//! A smaller exact programme is kept as a discovery. The same source and
//! gate family is refused later, and that refusal is not charged.
//! A late arrival kept by the governor is not a discovery and is not a
//! charged contest. [`input_comparison`] counts raw sample bytes, a
//! structural summary, and the planner's costs. The samples and the
//! programme stay local. The summary is not exact evidence.
//! The same block, source, and proposal fingerprint is not purchased again.
//! That refusal is not charged. The fingerprint does not keep the gate samples.
//! A memory ceiling, when set, refuses a missing local byte count or a
//! local sum past the ceiling. The refusal is not charged. Remote bytes stay
//! out of that sum. The counts are not peak RSS.
//! [`lifecycle`] evaluates the host benefit from caller-supplied terms.
//! End-user decode savings stay off those books unless the host funds
//! reconstruction. A non-positive result is not viable, and a viable result
//! does not authorise spend. Neither prices a provider.
//! None of these admit a candidate into an encoder. Wall time is not CPU
//! time, and peak memory is not measured.

use std::cmp::Ordering;
use std::time::Instant;

use sha2::{Digest, Sha256};
use vvf_compiler::{coded::encode_coded, CompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video};
use vvf_decoder::Decoder;

use crate::protocol::MAX_RESPONSE_BYTES;

pub const CONTRACT_VERSION: u16 = 1;
pub const MAX_SIDE: u32 = 1024;
pub const MAX_FRAMES: u32 = 16;

/// A structurally valid proposal. Pixel equality is [`verify`], not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub contract_version: u16,
    pub block_id: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    /// SHA-256 of source frames in order, each pixel row-major RGB.
    /// Dimensions are bound separately and are not inside the digest.
    pub source_commitment: [u8; 32],
    /// One schedule per spatial pixel, row-major. Each schedule covers
    /// `0..frames` without gaps.
    pub schedules: Vec<Vec<Gate>>,
}

/// Research size comparison. Neither byte count is a production admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContestReport {
    pub generative_file_bytes: usize,
    pub deterministic_file_bytes: usize,
    /// Version-13 file of the zero-error plan with piecewise search on.
    pub piecewise_file_bytes: usize,
    /// Smaller of `deterministic_file_bytes` and `piecewise_file_bytes`.
    pub best_deterministic_file_bytes: usize,
    pub generative_programme_bytes: usize,
    pub deterministic_programme_bytes: usize,
    pub samples_bytes: usize,
    /// Wall time of one exact decode of the generative programme.
    pub generative_decode_ns: u128,
    /// Wall time of one exact decode of the deterministic programme.
    pub deterministic_decode_ns: u128,
    /// Wall time of generative frame 0 inside that decode.
    pub generative_first_frame_ns: u128,
    pub verdict: Verdict,
    /// Whether the proposal repeated the planner or only tied its file.
    pub harvest: Harvest,
    /// Exact reconstruction and a strictly smaller version-13 file than both
    /// the default plan and the piecewise plan. Still not a bitstream write.
    pub smaller_file: bool,
}

/// How the generative file compares with the best deterministic file.
/// Equal and larger are not advantages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Matched,
    LargerFile,
    SmallerFile,
}

/// What to do with a verified proposal. A repeated planner programme is not
/// purchased again. A smaller file is research evidence, not admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harvest {
    AlreadyEmitted,
    SameFile,
    LargerFile,
    SmallerFile,
}

/// Size relationship inside a [`Baseline`]. This does not request inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opportunity {
    /// The planner programme is no larger than the samples file.
    ProgrammeWithinSamples,
    /// The planner programme lost to samples. A later exact proposal has to
    /// beat `file_bytes`. This does not authorise a provider call.
    ProgrammeLostToSamples {
        file_bytes: usize,
        programme_bytes: usize,
        samples_bytes: usize,
    },
}

/// Whether a candidate is still before its commitment deadline.
/// At the deadline the candidate is late. The encoder does not wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    InTime,
    Late,
}

/// Why [`Governor::consider`] will not run a contest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Budget,
    Late,
    AlreadyEmitted,
    /// The planner programme is already no larger than the samples file.
    NoSizeGap,
    /// A purse or a treasury is configured and this contest has no quote.
    Unquoted,
    /// The quote is above the per-call ceiling.
    PerCall,
    /// This block's charged total would pass the per-block ceiling.
    PerBlock,
    /// This file's charged total would pass the per-file ceiling.
    PerFile,
    /// The quote would pass the global research budget.
    Global,
    /// Provider ceilings are configured and this contest names none.
    Unnamed,
    /// The named provider has no ceiling on this treasury.
    UnknownProvider,
    /// The quote would pass that provider's ceiling.
    Provider,
    /// Spend has reached the treasury's termination threshold.
    Terminated,
    /// This source and gate family already has a smaller-file discovery.
    Known,
    /// This block, source, and proposal fingerprint already has a charged contest.
    Duplicate,
    /// A memory ceiling is set and a local byte count is missing.
    Unaccounted,
    /// The local byte sum would pass the memory ceiling.
    Memory,
}

/// Gate families present in one proposal. Order is stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Constant,
    Linear,
    PiecewiseLinear,
    Raw,
}

/// One exact programme whose version-13 file was strictly smaller than both
/// deterministic plans. `model` stays empty. This path does not call a model.
/// Decode fields are wall times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub source_commitment: [u8; 32],
    pub families: Vec<Family>,
    pub gates: usize,
    /// `best_deterministic_file_bytes - generative_file_bytes`. Always positive.
    pub file_savings: usize,
    pub generative_decode_ns: u128,
    pub deterministic_decode_ns: u128,
    /// Generative decode wall time was strictly below the deterministic decode.
    pub faster_decode: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub cost: Option<u64>,
}

/// One candidate that arrived at or after its deadline.
/// The programme was not compiled and the quote was not charged.
/// Samples are not copied. This is not a discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateRecord {
    pub block_id: String,
    pub source_commitment: [u8; 32],
    pub families: Vec<Family>,
    pub now_ns: u64,
    pub deadline_ns: u64,
    pub provider: Option<String>,
    pub cost: Option<u64>,
}

/// Caller-supplied byte counts for one attempt. This is not peak RSS.
/// Remote bytes are not part of the local sum. `None` there means the
/// remote cost is unidentified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    pub source_bytes: Option<u64>,
    pub candidate_bytes: Option<u64>,
    pub preparation_bytes: Option<u64>,
    pub response_bytes: Option<u64>,
    pub compilation_bytes: Option<u64>,
    pub verification_bytes: Option<u64>,
    pub concurrent_bytes: Option<u64>,
    pub child_bytes: Option<u64>,
    pub remote_bytes: Option<u64>,
}

/// Local sum accepted for one attempt, plus the separate remote count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUse {
    pub local_bytes: u64,
    pub remote_bytes: Option<u64>,
}

/// Facts known before a contest. `cost` uses the caller's integer unit.
/// No currency is implied. A viable [`Benefit`] does not fill `cost`.
/// `provider` is read only when the treasury has provider ceilings.
/// `footprint` is read only when a memory ceiling is configured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen<'a> {
    pub now_ns: u64,
    pub deadline_ns: u64,
    pub opportunity: Option<Opportunity>,
    pub cost: Option<u64>,
    pub provider: Option<&'a str>,
    pub footprint: Option<Footprint>,
}

/// One charged contest, including a failure. `harvest` is absent when the
/// contest returned an error. Negative results stay in the log.
/// `fingerprint` identifies the gates. It does not contain their samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub block_id: String,
    pub source_commitment: [u8; 32],
    /// SHA-256 of the schedules. Raw samples are hashed and not stored.
    pub fingerprint: [u8; 32],
    pub harvest: Option<Harvest>,
    pub smaller_file: bool,
}

/// Global research budget, in the caller's integer unit.
/// Several file governors may draw it, one call at a time.
/// Provider ceilings are caller-supplied names and limits. This does not
/// price a provider or open a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Treasury {
    limit: u64,
    spent: u64,
    providers: Vec<ProviderCap>,
    termination: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProviderCap {
    name: String,
    limit: u64,
    spent: u64,
}

impl Treasury {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            spent: 0,
            providers: Vec::new(),
            termination: None,
        }
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// Close the run once `spent` reaches `threshold`. A later quote is
    /// refused. The quote that reaches the threshold is still judged by the
    /// other ceilings. A second call, or a threshold above the global limit,
    /// is rejected. A threshold of zero closes the run before any spend.
    pub fn terminate_at(&mut self, threshold: u64) -> Result<(), Error> {
        if self.termination.is_some() || threshold > self.limit {
            return Err(Error::Invalid("GBR-E termination"));
        }
        self.termination = Some(threshold);
        Ok(())
    }

    /// `true` once a threshold is set and spend has reached it.
    pub fn terminated(&self) -> bool {
        match self.termination {
            Some(threshold) => self.spent >= threshold,
            None => false,
        }
    }

    /// Record one provider ceiling. The name is matched exactly.
    /// An empty name, a name longer than 128 bytes, a control character,
    /// or a repeated name is rejected.
    pub fn cap_provider(&mut self, name: &str, limit: u64) -> Result<(), Error> {
        if name.is_empty()
            || name.len() > 128
            || name.chars().any(char::is_control)
            || self.providers.iter().any(|cap| cap.name == name)
        {
            return Err(Error::Invalid("GBR-E provider"));
        }
        self.providers.push(ProviderCap {
            name: name.to_string(),
            limit,
            spent: 0,
        });
        Ok(())
    }

    /// Charged total for a configured provider. `None` when the name is absent.
    pub fn provider_spent(&self, name: &str) -> Option<u64> {
        self.providers
            .iter()
            .find(|cap| cap.name == name)
            .map(|cap| cap.spent)
    }

    fn draw(&mut self, cost: u64, provider: Option<&str>) -> Result<(), Error> {
        let index = if self.providers.is_empty() {
            None
        } else {
            let name = provider.ok_or(Error::Invalid("GBR-E provider"))?;
            Some(
                self.providers
                    .iter()
                    .position(|cap| cap.name == name)
                    .ok_or(Error::Invalid("GBR-E provider"))?,
            )
        };
        let provider_next = match index {
            Some(index) => Some(
                self.providers[index]
                    .spent
                    .checked_add(cost)
                    .ok_or(Error::Limit("GBR-E treasury"))?,
            ),
            None => None,
        };
        let global_next = self
            .spent
            .checked_add(cost)
            .ok_or(Error::Limit("GBR-E treasury"))?;
        if let (Some(index), Some(next)) = (index, provider_next) {
            self.providers[index].spent = next;
        }
        self.spent = global_next;
        Ok(())
    }
}

/// Call budget, optional purse, optional memory ceiling, retained contest
/// notes, discoveries, and late arrivals. This does not call a provider.
/// One governor is one file purse.
/// A [`Treasury`] passed to [`Governor::consider`] is the budget shared by files.
/// Provider ceilings on that treasury are enforced with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Governor {
    calls_remaining: u32,
    notes: Vec<Note>,
    purse: Option<Purse>,
    charges: Vec<Charge>,
    discoveries: Vec<Discovery>,
    late: Vec<LateRecord>,
    memory: Option<u64>,
    uses: Vec<MemoryUse>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Purse {
    per_call: u64,
    per_block: u64,
    per_file: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Charge {
    block_id: String,
    source_commitment: [u8; 32],
    cost: u64,
}

/// Deterministic encode and decode of one source block. No proposal.
/// `plan_ns`, `encode_ns`, and `decode_ns` are wall times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Baseline {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub source_commitment: [u8; 32],
    pub reconstruction_commitment: [u8; 32],
    pub file_bytes: usize,
    pub programme_bytes: usize,
    pub samples_bytes: usize,
    pub plan_ns: u128,
    pub encode_ns: u128,
    pub decode_ns: u128,
    pub first_frame_ns: u128,
}

struct DecodeRun {
    total_ns: u128,
    first_frame_ns: u128,
    reconstruction_commitment: [u8; 32],
}

/// SHA-256 over concatenated RGB samples. No width, height, or frame count.
pub fn commitment(video: &Video) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for frame in &video.frames {
        for pixel in frame {
            hasher.update(pixel);
        }
    }
    hasher.finalize().into()
}

pub fn commitment_hex(video: &Video) -> String {
    encode_hex(&commitment(video))
}

pub fn parse(bytes: &[u8]) -> Result<Proposal, Error> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(Error::Limit("GBR-E response bytes"));
    }
    let document: Document =
        serde_json::from_slice(bytes).map_err(|_| Error::Invalid("GBR-E candidate JSON"))?;
    if document.contract_version != CONTRACT_VERSION {
        return Err(Error::Unsupported("GBR-E contract version"));
    }
    if document.block_id.is_empty()
        || document.block_id.len() > 128
        || document.block_id.chars().any(char::is_control)
    {
        return Err(Error::Invalid("GBR-E block identity"));
    }
    let pixels = shape(document.width, document.height, document.frames)?;
    if document.timebase_num == 0 || document.timebase_den == 0 {
        return Err(Error::Invalid("GBR-E timebase"));
    }
    if document.schedules.len() != pixels {
        return Err(Error::Invalid("GBR-E schedule count"));
    }
    let mut schedules = Vec::with_capacity(pixels);
    for schedule in document.schedules {
        schedules.push(schedule_gates(&schedule.gates, document.frames)?);
    }
    Ok(Proposal {
        contract_version: document.contract_version,
        block_id: document.block_id,
        width: document.width,
        height: document.height,
        frames: document.frames,
        timebase_num: document.timebase_num,
        timebase_den: document.timebase_den,
        source_commitment: decode_hex(&document.source_commitment)?,
        schedules,
    })
}

/// Bind the proposal to `source` and build a programme. This does not compare
/// reconstructed pixels with the source.
pub fn compile(proposal: &Proposal, source: &Video, limits: &Limits) -> Result<Programme, Error> {
    bind(proposal, source, limits)?;
    let programme = Programme {
        width: source.width,
        height: source.height,
        timebase_num: source.timebase_num,
        timebase_den: source.timebase_den,
        frame_count: proposal.frames,
        pixels: proposal.schedules.clone(),
    };
    programme.validate(limits)?;
    Ok(programme)
}

/// Require every decoded sample to equal `source`.
pub fn verify(programme: &Programme, source: &Video, limits: &Limits) -> Result<(), Error> {
    decode_exact(programme, source, limits).map(|_| ())
}

/// Sorted unique gate families used by `proposal`.
pub fn families(proposal: &Proposal) -> Vec<Family> {
    let mut found = Vec::new();
    for schedule in &proposal.schedules {
        for gate in schedule {
            let family = match &gate.kind {
                GateKind::Constant => Family::Constant,
                GateKind::Linear { .. } => Family::Linear,
                GateKind::PiecewiseLinear { .. } => Family::PiecewiseLinear,
                GateKind::Raw { .. } => Family::Raw,
            };
            if !found.contains(&family) {
                found.push(family);
            }
        }
    }
    found.sort();
    found
}

/// SHA-256 of the schedules. The same gates produce the same digest.
/// Raw samples are included in the hash and are not retained by the caller
/// of this function.
pub fn fingerprint(proposal: &Proposal) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(len_bytes(proposal.schedules.len()));
    for schedule in &proposal.schedules {
        hasher.update(len_bytes(schedule.len()));
        for gate in schedule {
            hasher.update(gate.start.to_le_bytes());
            hasher.update(gate.end.to_le_bytes());
            hasher.update(gate.reference);
            match &gate.kind {
                GateKind::Constant => hasher.update([0u8]),
                GateKind::Linear { end } => {
                    hasher.update([1u8]);
                    hasher.update(end);
                }
                GateKind::PiecewiseLinear { knots } => {
                    hasher.update([2u8]);
                    hasher.update(len_bytes(knots.len()));
                    for (offset, rgb) in knots {
                        hasher.update(offset.to_le_bytes());
                        hasher.update(rgb);
                    }
                }
                GateKind::Raw { samples } => {
                    hasher.update([3u8]);
                    hasher.update(len_bytes(samples.len()));
                    for rgb in samples {
                        hasher.update(rgb);
                    }
                }
            }
        }
    }
    hasher.finalize().into()
}

fn len_bytes(len: usize) -> [u8; 8] {
    u64::try_from(len).unwrap_or(u64::MAX).to_le_bytes()
}

/// In time only while `now_ns < deadline_ns`.
pub fn arrival(now_ns: u64, deadline_ns: u64) -> Arrival {
    if now_ns < deadline_ns {
        Arrival::InTime
    } else {
        Arrival::Late
    }
}

/// Run [`contest`] only when the candidate is in time. A late candidate is
/// `Ok(None)` and is not compiled.
pub fn contest_if_in_time(
    proposal: &Proposal,
    source: &Video,
    limits: &Limits,
    now_ns: u64,
    deadline_ns: u64,
) -> Result<Option<ContestReport>, Error> {
    if arrival(now_ns, deadline_ns) == Arrival::Late {
        return Ok(None);
    }
    contest(proposal, source, limits).map(Some)
}

impl Governor {
    pub fn new(calls_remaining: u32) -> Self {
        Self {
            calls_remaining,
            notes: Vec::new(),
            purse: None,
            charges: Vec::new(),
            discoveries: Vec::new(),
            late: Vec::new(),
            memory: None,
            uses: Vec::new(),
        }
    }

    /// Ceilings for one file. A later call replaces the earlier purse.
    /// Charged totals are kept. A viable lifecycle benefit is not a ceiling.
    pub fn with_purse(mut self, per_call: u64, per_block: u64, per_file: u64) -> Self {
        self.purse = Some(Purse {
            per_call,
            per_block,
            per_file,
        });
        self
    }

    /// Local byte ceiling for this governor. A later call replaces it.
    /// Recorded uses are kept. The limit is not peak RSS and does not meet
    /// the 512 MiB target by itself.
    pub fn with_memory(mut self, limit: u64) -> Self {
        self.memory = Some(limit);
        self
    }

    pub fn calls_remaining(&self) -> u32 {
        self.calls_remaining
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// Smaller-file discoveries. This does not include tied or larger files.
    pub fn discoveries(&self) -> &[Discovery] {
        &self.discoveries
    }

    /// Late arrivals. This does not include in-time contests.
    pub fn late_records(&self) -> &[LateRecord] {
        &self.late
    }

    /// Store a smaller-file discovery. A report that is not
    /// [`Harvest::SmallerFile`], or that does not save any file bytes, is
    /// ignored. A repeated source and gate family is ignored. This does not
    /// decode, and it does not charge a call. `model` is left empty.
    pub fn remember(
        &mut self,
        proposal: &Proposal,
        report: &ContestReport,
        screen: Screen<'_>,
    ) -> bool {
        if report.harvest != Harvest::SmallerFile || !report.smaller_file {
            return false;
        }
        let Some(file_savings) = report
            .best_deterministic_file_bytes
            .checked_sub(report.generative_file_bytes)
        else {
            return false;
        };
        if file_savings == 0 || self.known_discovery(proposal) {
            return false;
        }
        let gates = proposal
            .schedules
            .iter()
            .fold(0usize, |sum, schedule| sum.saturating_add(schedule.len()));
        self.discoveries.push(Discovery {
            source_commitment: proposal.source_commitment,
            families: families(proposal),
            gates,
            file_savings,
            generative_decode_ns: report.generative_decode_ns,
            deterministic_decode_ns: report.deterministic_decode_ns,
            faster_decode: report.generative_decode_ns < report.deterministic_decode_ns,
            provider: screen.provider.map(str::to_string),
            model: None,
            cost: screen.cost,
        });
        true
    }

    /// Keep a late candidate. An in-time candidate is not stored.
    /// The same block, source commitment, gate family, and deadline is stored
    /// once. This does not compile, decode, or charge. Samples are not copied.
    pub fn retain_late(&mut self, proposal: &Proposal, screen: Screen<'_>) -> bool {
        if arrival(screen.now_ns, screen.deadline_ns) != Arrival::Late {
            return false;
        }
        let families = families(proposal);
        if self.late.iter().any(|found| {
            found.block_id == proposal.block_id
                && found.source_commitment == proposal.source_commitment
                && found.families == families
                && found.deadline_ns == screen.deadline_ns
        }) {
            return false;
        }
        self.late.push(LateRecord {
            block_id: proposal.block_id.clone(),
            source_commitment: proposal.source_commitment,
            families,
            now_ns: screen.now_ns,
            deadline_ns: screen.deadline_ns,
            provider: screen.provider.map(str::to_string),
            cost: screen.cost,
        });
        true
    }

    fn known_discovery(&self, proposal: &Proposal) -> bool {
        let families = families(proposal);
        self.discoveries.iter().any(|found| {
            found.source_commitment == proposal.source_commitment && found.families == families
        })
    }

    /// Sum of quotes already charged on this governor.
    pub fn file_spent(&self) -> u64 {
        spent(&self.charges, |_| true)
    }

    /// Configured local byte ceiling. `None` when memory is not enforced.
    pub fn memory_limit(&self) -> Option<u64> {
        self.memory
    }

    /// Local sums for attempts that ran. Remote bytes stay separate.
    pub fn memory_uses(&self) -> &[MemoryUse] {
        &self.uses
    }

    /// Late, then already emitted, then no size gap, then a terminated run,
    /// then a known discovery, then a duplicate proposal, then the memory
    /// ceiling, then the purse, then a provider ceiling, then the global
    /// budget, then a spent call budget.
    /// This does not charge a call. With neither a purse nor a treasury,
    /// `cost` is ignored. With no memory ceiling, `footprint` is ignored.
    /// `opportunity` of `None` skips the size check.
    pub fn consider(
        &self,
        proposal: &Proposal,
        screen: Screen<'_>,
        treasury: Option<&Treasury>,
    ) -> Result<(), Refusal> {
        if arrival(screen.now_ns, screen.deadline_ns) == Arrival::Late {
            return Err(Refusal::Late);
        }
        if self.notes.iter().any(|note| {
            note.block_id == proposal.block_id
                && note.source_commitment == proposal.source_commitment
                && note.harvest == Some(Harvest::AlreadyEmitted)
        }) {
            return Err(Refusal::AlreadyEmitted);
        }
        if matches!(
            screen.opportunity,
            Some(Opportunity::ProgrammeWithinSamples)
        ) {
            return Err(Refusal::NoSizeGap);
        }
        if treasury.is_some_and(Treasury::terminated) {
            return Err(Refusal::Terminated);
        }
        if self.known_discovery(proposal) {
            return Err(Refusal::Known);
        }
        if self.duplicate(proposal) {
            return Err(Refusal::Duplicate);
        }
        self.memory_allow(screen.footprint)?;
        self.limits_allow(proposal, screen.cost, screen.provider, treasury)?;
        if self.calls_remaining == 0 {
            return Err(Refusal::Budget);
        }
        Ok(())
    }

    /// Charge one call and run `contest` only when [`Self::consider`] allows it.
    /// A refusal is `Ok(None)` and does not charge. A late refusal is kept by
    /// [`Self::retain_late`] and is not compiled. Any other refusal is not
    /// stored. A contest error stays charged, including its quote on the file
    /// purse, the provider ceiling, and the treasury.
    pub fn observe(
        &mut self,
        proposal: &Proposal,
        source: &Video,
        limits: &Limits,
        screen: Screen<'_>,
        treasury: Option<&mut Treasury>,
    ) -> Result<Option<ContestReport>, Error> {
        if let Err(refusal) = self.consider(proposal, screen, treasury.as_deref()) {
            if refusal == Refusal::Late {
                self.retain_late(proposal, screen);
            }
            return Ok(None);
        }
        if let (Some(treasury), Some(cost)) = (treasury, screen.cost) {
            treasury.draw(cost, screen.provider)?;
        }
        self.calls_remaining -= 1;
        if let (Some(_purse), Some(cost)) = (self.purse, screen.cost) {
            self.charges.push(Charge {
                block_id: proposal.block_id.clone(),
                source_commitment: proposal.source_commitment,
                cost,
            });
        }
        let digest = fingerprint(proposal);
        if let Some(footprint) = screen.footprint {
            if let LocalSum::Total(local_bytes) = local_bytes(&footprint) {
                self.uses.push(MemoryUse {
                    local_bytes,
                    remote_bytes: footprint.remote_bytes,
                });
            }
        }
        match contest(proposal, source, limits) {
            Ok(report) => {
                self.notes.push(Note {
                    block_id: proposal.block_id.clone(),
                    source_commitment: proposal.source_commitment,
                    fingerprint: digest,
                    harvest: Some(report.harvest),
                    smaller_file: report.smaller_file,
                });
                self.remember(proposal, &report, screen);
                Ok(Some(report))
            }
            Err(err) => {
                self.notes.push(Note {
                    block_id: proposal.block_id.clone(),
                    source_commitment: proposal.source_commitment,
                    fingerprint: digest,
                    harvest: None,
                    smaller_file: false,
                });
                Err(err)
            }
        }
    }

    fn memory_allow(&self, footprint: Option<Footprint>) -> Result<(), Refusal> {
        let Some(limit) = self.memory else {
            return Ok(());
        };
        let Some(footprint) = footprint else {
            return Err(Refusal::Unaccounted);
        };
        match local_bytes(&footprint) {
            LocalSum::Unaccounted => Err(Refusal::Unaccounted),
            LocalSum::Overflow => Err(Refusal::Memory),
            LocalSum::Total(total) if total > limit => Err(Refusal::Memory),
            LocalSum::Total(_) => Ok(()),
        }
    }

    fn duplicate(&self, proposal: &Proposal) -> bool {
        let digest = fingerprint(proposal);
        self.notes.iter().any(|note| {
            note.block_id == proposal.block_id
                && note.source_commitment == proposal.source_commitment
                && note.fingerprint == digest
        })
    }

    fn limits_allow(
        &self,
        proposal: &Proposal,
        cost: Option<u64>,
        provider: Option<&str>,
        treasury: Option<&Treasury>,
    ) -> Result<(), Refusal> {
        if self.purse.is_none() && treasury.is_none() {
            return Ok(());
        }
        let Some(cost) = cost else {
            return Err(Refusal::Unquoted);
        };
        if let Some(purse) = self.purse {
            if cost > purse.per_call {
                return Err(Refusal::PerCall);
            }
            let block = spent(&self.charges, |charge| {
                charge.block_id == proposal.block_id
                    && charge.source_commitment == proposal.source_commitment
            });
            if exceeds(block, cost, purse.per_block) {
                return Err(Refusal::PerBlock);
            }
            if exceeds(self.file_spent(), cost, purse.per_file) {
                return Err(Refusal::PerFile);
            }
        }
        if let Some(treasury) = treasury {
            if !treasury.providers.is_empty() {
                let Some(name) = provider else {
                    return Err(Refusal::Unnamed);
                };
                let Some(cap) = treasury.providers.iter().find(|cap| cap.name == name) else {
                    return Err(Refusal::UnknownProvider);
                };
                if exceeds(cap.spent, cost, cap.limit) {
                    return Err(Refusal::Provider);
                }
            }
            if exceeds(treasury.spent, cost, treasury.limit) {
                return Err(Refusal::Global);
            }
        }
        Ok(())
    }
}

fn spent(charges: &[Charge], keep: impl Fn(&Charge) -> bool) -> u64 {
    charges
        .iter()
        .filter(|charge| keep(charge))
        .fold(0, |sum, charge| sum.saturating_add(charge.cost))
}

enum LocalSum {
    Unaccounted,
    Overflow,
    Total(u64),
}

fn local_bytes(footprint: &Footprint) -> LocalSum {
    let parts = [
        footprint.source_bytes,
        footprint.candidate_bytes,
        footprint.preparation_bytes,
        footprint.response_bytes,
        footprint.compilation_bytes,
        footprint.verification_bytes,
        footprint.concurrent_bytes,
        footprint.child_bytes,
    ];
    if parts.iter().any(Option::is_none) {
        return LocalSum::Unaccounted;
    }
    let mut total = 0u64;
    for part in parts.into_iter().flatten() {
        match total.checked_add(part) {
            Some(sum) => total = sum,
            None => return LocalSum::Overflow,
        }
    }
    LocalSum::Total(total)
}

fn exceeds(spent: u64, cost: u64, limit: u64) -> bool {
    match spent.checked_add(cost) {
        Some(total) => total > limit,
        None => true,
    }
}

/// Plan, encode, and decode `source` with the deterministic compiler.
/// The shape cap matches contract version 1.
pub fn baseline(source: &Video, limits: &Limits) -> Result<Baseline, Error> {
    let frames = u32::try_from(source.frames.len()).map_err(|_| Error::Limit("GBR-E frames"))?;
    shape(source.width, source.height, frames)?;
    source.validate(limits)?;
    let started = Instant::now();
    let programme = vvf_compiler::compile(
        source,
        &lossless_options(source.frames.len(), false),
        limits,
    )?;
    let plan_ns = started.elapsed().as_nanos();
    let decoded = decode_exact(&programme, source, limits)?;
    let scene = field_only(programme);
    let started = Instant::now();
    let file = encode_coded(&scene, Some(source), limits)?;
    let encode_ns = started.elapsed().as_nanos();
    Ok(Baseline {
        width: source.width,
        height: source.height,
        frames,
        source_commitment: commitment(source),
        reconstruction_commitment: decoded.reconstruction_commitment,
        file_bytes: file.len(),
        programme_bytes: encode_programme(&scene, limits)?.len(),
        samples_bytes: encode_samples(source, limits)?.len(),
        plan_ns,
        encode_ns,
        decode_ns: decoded.total_ns,
        first_frame_ns: decoded.first_frame_ns,
    })
}

/// Default plan against the same plan with piecewise search enabled.
/// Both files are version-13 contests. A smaller piecewise file is still
/// deterministic. It does not request inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PiecewiseControl {
    pub baseline_file_bytes: usize,
    pub piecewise_file_bytes: usize,
    pub smaller_file: bool,
}

/// Caller-supplied lifecycle terms, in one integer unit.
/// No currency, discount rate, or provider price is implied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    /// Storage change over the retention period. Negative means a larger file.
    pub storage_delta: i64,
    /// Transmission change per delivery. Negative means more to send.
    pub transmission_delta: i64,
    /// Decode change per delivery.
    pub decode_delta: i64,
    /// Applicable deliveries.
    pub deliveries: u64,
    /// Additional generative encoding expenditure. Negative is rejected.
    pub generative_cost: i64,
    /// The host performs or funds reconstruction.
    pub host_funds_decode: bool,
}

/// `stated` is ΔCₛ + V(ΔCₜ + ΔC𝒹) − Cᵍ. `host` includes decode only when
/// the host funds it. `viable` follows `host` and requires a positive result.
/// Neither field admits a candidate or authorises a provider call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Benefit {
    pub stated: i64,
    pub host: i64,
    pub viable: bool,
}

/// Host books for one asset. Decode stays in `stated` and out of `host`
/// unless [`Lifecycle::host_funds_decode`] is set. Zero is not viable.
pub fn lifecycle(terms: &Lifecycle) -> Result<Benefit, Error> {
    if terms.generative_cost < 0 {
        return Err(Error::Invalid("GBR-E generative cost"));
    }
    let with_decode = i128::from(terms.transmission_delta) + i128::from(terms.decode_delta);
    let stated = books(terms, with_decode)?;
    let per_delivery = if terms.host_funds_decode {
        with_decode
    } else {
        i128::from(terms.transmission_delta)
    };
    let host = books(terms, per_delivery)?;
    Ok(Benefit {
        stated,
        host,
        viable: host > 0,
    })
}

fn books(terms: &Lifecycle, per_delivery: i128) -> Result<i64, Error> {
    let delivered = per_delivery
        .checked_mul(i128::from(terms.deliveries))
        .ok_or(Error::Limit("GBR-E lifecycle"))?;
    let net = i128::from(terms.storage_delta)
        .checked_add(delivered)
        .and_then(|sum| sum.checked_sub(i128::from(terms.generative_cost)))
        .ok_or(Error::Limit("GBR-E lifecycle"))?;
    i64::try_from(net).map_err(|_| Error::Limit("GBR-E lifecycle"))
}

/// Classify a finished baseline. No network, and no provider request.
pub fn opportunity(measured: &Baseline) -> Opportunity {
    if measured.programme_bytes <= measured.samples_bytes {
        Opportunity::ProgrammeWithinSamples
    } else {
        Opportunity::ProgrammeLostToSamples {
            file_bytes: measured.file_bytes,
            programme_bytes: measured.programme_bytes,
            samples_bytes: measured.samples_bytes,
        }
    }
}

/// Which local description was prepared. None of these is a verified programme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    /// `width * height * frames * 3`. The samples stay local.
    Raw,
    /// Channel bounds, horizontal neighbour changes, and temporal steps.
    Structural,
    /// Baseline file sizes and the opportunity class. The programme stays local.
    Planner,
}

/// Byte count of one prepared description. `prepare_ns` is wall time.
/// Network transmission and inference expenditure are not measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputBrief {
    pub mode: InputMode,
    pub bytes: usize,
    pub prepare_ns: u128,
}

impl InputBrief {
    /// A byte count is not a verified programme.
    pub fn exact_evidence(&self) -> bool {
        false
    }
}

/// Fixed structural record. These counts do not reconstruct the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Structure {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub channel_min: [u8; 3],
    pub channel_max: [u8; 3],
    /// Pixels that differ from the same pixel in the previous frame.
    /// The first frame contributes nothing.
    pub temporal_changes: u64,
    /// Largest absolute per-channel change between consecutive frames.
    pub max_temporal_step: u8,
    /// Horizontal neighbour pairs whose RGB differs, summed over frames.
    pub horizontal_changes: u64,
}

/// Raw, structural, and planner sizes for one source.
/// A smaller brief is a size fact. It does not request inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputComparison {
    pub raw: InputBrief,
    pub structure: Structure,
    pub structural: InputBrief,
    pub planner: InputBrief,
    pub structural_smaller_than_raw: bool,
    pub planner_smaller_than_raw: bool,
}

/// Encoded size of [`encode_structure`].
pub const STRUCTURAL_BRIEF_BYTES: usize = 36;
/// Encoded size of [`encode_planner`].
pub const PLANNER_BRIEF_BYTES: usize = 58;

/// RGB sample bytes. The samples are not copied into the brief.
pub fn raw_brief(source: &Video, limits: &Limits) -> Result<InputBrief, Error> {
    let started = Instant::now();
    let bytes = raw_sample_bytes(source, limits)?;
    Ok(InputBrief {
        mode: InputMode::Raw,
        bytes,
        prepare_ns: started.elapsed().as_nanos(),
    })
}

/// Channel bounds and change counts for `source`.
pub fn structural_brief(source: &Video, limits: &Limits) -> Result<(Structure, InputBrief), Error> {
    let started = Instant::now();
    let structure = structure(source, limits)?;
    let encoded = encode_structure(&structure);
    Ok((
        structure,
        InputBrief {
            mode: InputMode::Structural,
            bytes: encoded.len(),
            prepare_ns: started.elapsed().as_nanos(),
        },
    ))
}

/// Costs and opportunity class for a finished baseline.
pub fn planner_brief(measured: &Baseline) -> Result<InputBrief, Error> {
    let started = Instant::now();
    let encoded = encode_planner(measured)?;
    Ok(InputBrief {
        mode: InputMode::Planner,
        bytes: encoded.len(),
        prepare_ns: started.elapsed().as_nanos(),
    })
}

/// Prepare all three descriptions. Planning time stays on [`Baseline`].
pub fn input_comparison(source: &Video, limits: &Limits) -> Result<InputComparison, Error> {
    let raw = raw_brief(source, limits)?;
    let (structure, structural) = structural_brief(source, limits)?;
    let measured = baseline(source, limits)?;
    let planner = planner_brief(&measured)?;
    Ok(InputComparison {
        structural_smaller_than_raw: structural.bytes < raw.bytes,
        planner_smaller_than_raw: planner.bytes < raw.bytes,
        raw,
        structure,
        structural,
        planner,
    })
}

/// Little-endian structural record. Byte 0 is the structural tag.
pub fn encode_structure(structure: &Structure) -> [u8; STRUCTURAL_BRIEF_BYTES] {
    let mut out = [0u8; STRUCTURAL_BRIEF_BYTES];
    out[0] = 1;
    out[1..5].copy_from_slice(&structure.width.to_le_bytes());
    out[5..9].copy_from_slice(&structure.height.to_le_bytes());
    out[9..13].copy_from_slice(&structure.frames.to_le_bytes());
    out[13..16].copy_from_slice(&structure.channel_min);
    out[16..19].copy_from_slice(&structure.channel_max);
    out[19..27].copy_from_slice(&structure.temporal_changes.to_le_bytes());
    out[27] = structure.max_temporal_step;
    out[28..36].copy_from_slice(&structure.horizontal_changes.to_le_bytes());
    out
}

/// Little-endian planner record. Byte 0 is the planner tag.
/// Byte 1 is 0 when the programme is within the samples file, and 1 when it lost.
pub fn encode_planner(measured: &Baseline) -> Result<[u8; PLANNER_BRIEF_BYTES], Error> {
    let mut out = [0u8; PLANNER_BRIEF_BYTES];
    out[0] = 2;
    out[1] = match opportunity(measured) {
        Opportunity::ProgrammeWithinSamples => 0,
        Opportunity::ProgrammeLostToSamples { .. } => 1,
    };
    out[2..10].copy_from_slice(&u64_len(measured.file_bytes)?.to_le_bytes());
    out[10..18].copy_from_slice(&u64_len(measured.programme_bytes)?.to_le_bytes());
    out[18..26].copy_from_slice(&u64_len(measured.samples_bytes)?.to_le_bytes());
    out[26..58].copy_from_slice(&measured.source_commitment);
    Ok(out)
}

fn raw_sample_bytes(source: &Video, limits: &Limits) -> Result<usize, Error> {
    let frames = bound_source(source, limits)?;
    let spatial = shape(source.width, source.height, frames)?;
    spatial
        .checked_mul(frames as usize)
        .and_then(|samples| samples.checked_mul(3))
        .ok_or(Error::Limit("GBR-E pixels"))
}

fn structure(source: &Video, limits: &Limits) -> Result<Structure, Error> {
    let frames = bound_source(source, limits)?;
    let width = source.width as usize;
    let mut channel_min = [255u8; 3];
    let mut channel_max = [0u8; 3];
    let mut temporal_changes = 0u64;
    let mut max_temporal_step = 0u8;
    let mut horizontal_changes = 0u64;
    for (index, frame) in source.frames.iter().enumerate() {
        let previous = index.checked_sub(1).map(|prior| &source.frames[prior]);
        for (offset, rgb) in frame.iter().enumerate() {
            for channel in 0..3 {
                channel_min[channel] = channel_min[channel].min(rgb[channel]);
                channel_max[channel] = channel_max[channel].max(rgb[channel]);
            }
            if offset % width + 1 < width && frame[offset + 1] != *rgb {
                horizontal_changes = horizontal_changes.saturating_add(1);
            }
            if let Some(previous) = previous {
                if previous[offset] != *rgb {
                    temporal_changes = temporal_changes.saturating_add(1);
                }
                for channel in 0..3 {
                    max_temporal_step =
                        max_temporal_step.max(rgb[channel].abs_diff(previous[offset][channel]));
                }
            }
        }
    }
    Ok(Structure {
        width: source.width,
        height: source.height,
        frames,
        channel_min,
        channel_max,
        temporal_changes,
        max_temporal_step,
        horizontal_changes,
    })
}

fn bound_source(source: &Video, limits: &Limits) -> Result<u32, Error> {
    let frames = u32::try_from(source.frames.len()).map_err(|_| Error::Limit("GBR-E frames"))?;
    shape(source.width, source.height, frames)?;
    source.validate(limits)?;
    Ok(frames)
}

fn u64_len(bytes: usize) -> Result<u64, Error> {
    u64::try_from(bytes).map_err(|_| Error::Limit("GBR-E input"))
}

/// Replan `source` with piecewise fitting on. The result is exact or an error.
/// `smaller_file` is a strictly smaller version-13 file than [`baseline`].
pub fn piecewise_control(source: &Video, limits: &Limits) -> Result<PiecewiseControl, Error> {
    let base = baseline(source, limits)?;
    let programme =
        vvf_compiler::compile(source, &lossless_options(source.frames.len(), true), limits)?;
    decode_exact(&programme, source, limits)?;
    let file = encode_coded(&field_only(programme), Some(source), limits)?;
    let piecewise_file_bytes = file.len();
    Ok(PiecewiseControl {
        baseline_file_bytes: base.file_bytes,
        piecewise_file_bytes,
        smaller_file: piecewise_file_bytes < base.file_bytes,
    })
}

/// Exactness first. Size uses the version-13 contest: coded programme,
/// sparse re-plan, and samples, for the default plan and for piecewise
/// search. `smaller_file` requires a file strictly below both.
pub fn contest(
    proposal: &Proposal,
    source: &Video,
    limits: &Limits,
) -> Result<ContestReport, Error> {
    let generative = compile(proposal, source, limits)?;
    let generative_decode = decode_exact(&generative, source, limits)?;
    let deterministic = vvf_compiler::compile(
        source,
        &lossless_options(source.frames.len(), false),
        limits,
    )?;
    let deterministic_decode = decode_exact(&deterministic, source, limits)?;
    let piecewise =
        vvf_compiler::compile(source, &lossless_options(source.frames.len(), true), limits)?;
    decode_exact(&piecewise, source, limits)?;
    let same_programme = generative == deterministic;

    let generative_scene = field_only(generative);
    let deterministic_scene = field_only(deterministic);
    let generative_file = encode_coded(&generative_scene, Some(source), limits)?;
    let deterministic_file = encode_coded(&deterministic_scene, Some(source), limits)?;
    let piecewise_file = encode_coded(&field_only(piecewise), Some(source), limits)?;
    let generative_programme = encode_programme(&generative_scene, limits)?;
    let deterministic_programme = encode_programme(&deterministic_scene, limits)?;
    let samples = encode_samples(source, limits)?;
    let generative_file_bytes = generative_file.len();
    let deterministic_file_bytes = deterministic_file.len();
    let piecewise_file_bytes = piecewise_file.len();
    let best_deterministic_file_bytes = deterministic_file_bytes.min(piecewise_file_bytes);
    if same_programme && generative_file_bytes != deterministic_file_bytes {
        return Err(Error::Invalid("GBR-E contest diverged"));
    }
    let verdict = match generative_file_bytes.cmp(&best_deterministic_file_bytes) {
        Ordering::Less => Verdict::SmallerFile,
        Ordering::Equal => Verdict::Matched,
        Ordering::Greater => Verdict::LargerFile,
    };
    let harvest = if same_programme {
        Harvest::AlreadyEmitted
    } else {
        match verdict {
            Verdict::Matched => Harvest::SameFile,
            Verdict::LargerFile => Harvest::LargerFile,
            Verdict::SmallerFile => Harvest::SmallerFile,
        }
    };
    Ok(ContestReport {
        generative_file_bytes,
        deterministic_file_bytes,
        piecewise_file_bytes,
        best_deterministic_file_bytes,
        generative_programme_bytes: generative_programme.len(),
        deterministic_programme_bytes: deterministic_programme.len(),
        samples_bytes: samples.len(),
        generative_decode_ns: generative_decode.total_ns,
        deterministic_decode_ns: deterministic_decode.total_ns,
        generative_first_frame_ns: generative_decode.first_frame_ns,
        verdict,
        harvest,
        smaller_file: verdict == Verdict::SmallerFile,
    })
}

fn lossless_options(frames: usize, piecewise: bool) -> CompileOptions {
    CompileOptions {
        max_error: 0,
        piecewise,
        max_segment_frames: frames,
        ..CompileOptions::default()
    }
}

fn decode_exact(
    programme: &Programme,
    source: &Video,
    limits: &Limits,
) -> Result<DecodeRun, Error> {
    if programme.width != source.width
        || programme.height != source.height
        || programme.frame_count as usize != source.frames.len()
        || programme.timebase_num != source.timebase_num
        || programme.timebase_den != source.timebase_den
    {
        return Err(Error::Invalid("GBR-E source binding"));
    }
    let decoder = Decoder::new(programme.clone(), *limits)?;
    let mut hasher = Sha256::new();
    let mut total_ns = 0u128;
    let mut first_frame_ns = 0u128;
    for (index, frame) in source.frames.iter().enumerate() {
        let tick = u32::try_from(index).map_err(|_| Error::Limit("GBR-E frames"))?;
        let started = Instant::now();
        let got = decoder.decode_frame(tick)?;
        let elapsed = started.elapsed().as_nanos();
        total_ns += elapsed;
        if index == 0 {
            first_frame_ns = elapsed;
        }
        if got != *frame {
            return Err(Error::Invalid("GBR-E inexact"));
        }
        for pixel in &got {
            hasher.update(pixel);
        }
    }
    Ok(DecodeRun {
        total_ns,
        first_frame_ns,
        reconstruction_commitment: hasher.finalize().into(),
    })
}

fn field_only(field: Programme) -> Scene {
    Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn bind(proposal: &Proposal, source: &Video, limits: &Limits) -> Result<(), Error> {
    source.validate(limits)?;
    shape(proposal.width, proposal.height, proposal.frames)?;
    if proposal.contract_version != CONTRACT_VERSION {
        return Err(Error::Unsupported("GBR-E contract version"));
    }
    if proposal.width != source.width
        || proposal.height != source.height
        || proposal.frames as usize != source.frames.len()
        || proposal.timebase_num != source.timebase_num
        || proposal.timebase_den != source.timebase_den
        || proposal.source_commitment != commitment(source)
    {
        return Err(Error::Invalid("GBR-E source binding"));
    }
    let pixels = proposal
        .width
        .checked_mul(proposal.height)
        .ok_or(Error::Limit("GBR-E pixels"))? as usize;
    if proposal.schedules.len() != pixels {
        return Err(Error::Invalid("GBR-E schedule count"));
    }
    Ok(())
}

fn shape(width: u32, height: u32, frames: u32) -> Result<usize, Error> {
    if width == 0
        || height == 0
        || frames == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || frames > MAX_FRAMES
    {
        return Err(Error::Invalid("GBR-E shape"));
    }
    let spatial = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("GBR-E pixels"))?;
    let samples = spatial
        .checked_mul(frames as usize)
        .ok_or(Error::Limit("GBR-E pixels"))?;
    if samples > crate::protocol::MAX_PIXELS {
        return Err(Error::Limit("GBR-E pixels"));
    }
    Ok(spatial)
}

fn schedule_gates(gates: &[GateDoc], frames: u32) -> Result<Vec<Gate>, Error> {
    if gates.is_empty() || gates.len() > frames as usize {
        return Err(Error::Invalid("GBR-E gate coverage"));
    }
    let mut cursor = 0u32;
    let mut schedule = Vec::with_capacity(gates.len());
    for gate in gates {
        let end = gate.end();
        if end <= cursor || end > frames {
            return Err(Error::Invalid("GBR-E gate coverage"));
        }
        let built = Gate {
            start: cursor,
            end,
            reference: gate.reference()?,
            kind: gate.kind(end - cursor)?,
        };
        built.validate()?;
        cursor = end;
        schedule.push(built);
    }
    if cursor != frames {
        return Err(Error::Invalid("GBR-E gate coverage"));
    }
    Ok(schedule)
}

fn decode_hex(text: &str) -> Result<[u8; 32], Error> {
    if text.len() != 64 {
        return Err(Error::Invalid("GBR-E commitment"));
    }
    let bytes = text.as_bytes();
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = (nibble(bytes[index * 2])? << 4) | nibble(bytes[index * 2 + 1])?;
    }
    Ok(out)
}

fn nibble(byte: u8) -> Result<u8, Error> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(Error::Invalid("GBR-E commitment")),
    }
}

fn encode_hex(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in bytes {
        out.push(HEX[(*byte >> 4) as usize] as char);
        out.push(HEX[(*byte & 0x0f) as usize] as char);
    }
    out
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    contract_version: u16,
    block_id: String,
    width: u32,
    height: u32,
    frames: u32,
    timebase_num: u32,
    timebase_den: u32,
    source_commitment: String,
    schedules: Vec<ScheduleDoc>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleDoc {
    gates: Vec<GateDoc>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum GateDoc {
    Constant { end: u32, rgb: Rgb },
    Linear { end: u32, first: Rgb, last: Rgb },
    PiecewiseLinear { end: u32, knots: Vec<KnotDoc> },
    Raw { end: u32, samples: Vec<Rgb> },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KnotDoc {
    offset: u32,
    rgb: Rgb,
}

impl GateDoc {
    fn end(&self) -> u32 {
        match self {
            Self::Constant { end, .. }
            | Self::Linear { end, .. }
            | Self::PiecewiseLinear { end, .. }
            | Self::Raw { end, .. } => *end,
        }
    }

    fn reference(&self) -> Result<Rgb, Error> {
        match self {
            Self::Constant { rgb, .. } => Ok(*rgb),
            Self::Linear { first, .. } => Ok(*first),
            Self::PiecewiseLinear { knots, .. } => knots
                .first()
                .filter(|knot| knot.offset == 0)
                .map(|knot| knot.rgb)
                .ok_or(Error::Invalid("GBR-E piecewise knot")),
            Self::Raw { samples, .. } => samples
                .first()
                .copied()
                .ok_or(Error::Invalid("GBR-E raw samples")),
        }
    }

    fn kind(&self, len: u32) -> Result<GateKind, Error> {
        match self {
            Self::Constant { .. } => Ok(GateKind::Constant),
            Self::Linear { last, .. } => Ok(GateKind::Linear { end: *last }),
            Self::PiecewiseLinear { knots, .. } => {
                if knots.len() > len as usize {
                    return Err(Error::Limit("GBR-E knots"));
                }
                Ok(GateKind::PiecewiseLinear {
                    knots: knots.iter().map(|knot| (knot.offset, knot.rgb)).collect(),
                })
            }
            Self::Raw { samples, .. } => {
                if samples.len() != len as usize {
                    return Err(Error::Invalid("GBR-E raw samples"));
                }
                Ok(GateKind::Raw {
                    samples: samples.clone(),
                })
            }
        }
    }
}
