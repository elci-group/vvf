// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded deterministic reconstruction and the local check that prices it.
//!
//! The executor calls [`vvf_decoder::Decoder`] on a constant or linear field.
//! The production decoder does not call this crate. Payloads use a private
//! layout for accounting. They are not a VVF bitstream, and this module does
//! not implement LANA-C or LANA-V.
//!
//! Visits are output samples. Exact admission decodes the original field
//! again and compares every sample. A LANA-P payload is decoded as well.
//! The check therefore costs at least as many sample visits as the native
//! reconstruction the return claims to avoid. A smaller programme is a size
//! fact. Skipping the re-decode because the host already held the picture
//! would report a saving this executor does not offer: [`price`] refuses a
//! check whose decode visits fall below the native sample count.
//! [`inspect`] can look at fewer samples without calling the decoder, and it
//! sets fidelity only when every sample was inspected.

use vvf_core::{Gate, GateKind, Limits, Programme, Rgb};
use vvf_decoder::Decoder;

use crate::admit::Evidence;
use crate::returns::ReturnForm;
use crate::Error;

/// Largest width or height this executor will reconstruct.
pub const MAX_EDGE: u32 = 64;

/// Largest frame count this executor will reconstruct.
pub const MAX_FRAMES: u32 = 4;

/// Largest sample count (`width × height × frames`) this executor will reconstruct.
pub const MAX_SAMPLES: u32 = 4096;

const VERSION: u8 = 1;
const PIXEL_MARK: &[u8; 5] = b"LANAR";
const PROGRAMME_MARK: &[u8; 5] = b"LANAP";
const TIMEBASE_NUM: u32 = 1;
const TIMEBASE_DEN: u32 = 24;

/// Colour law of one reconstruction job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Constant(Rgb),
    Linear { start: Rgb, end: Rgb },
}

/// A field small enough to decode inside the LANA experiment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fill: Fill,
}

/// Samples produced by one canonical decode, and the visits that decode spent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executed {
    pub samples: Vec<Rgb>,
    pub visits: u64,
}

/// Local comparison of a returned payload with a fresh canonical decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub fidelity_ok: bool,
    pub integrity_ok: bool,
    /// Samples produced by [`Decoder`] while checking. This includes the
    /// original field and, for LANA-P, the programme carried in the payload.
    pub decode_visits: u64,
    /// Samples walked while comparing the return with the original field.
    pub compare_visits: u64,
}

impl Check {
    /// Decode visits plus comparison visits.
    pub fn visits(self) -> Result<u64, Error> {
        self.decode_visits
            .checked_add(self.compare_visits)
            .ok_or(Error::Limit("LANA reconstruction"))
    }
}

/// Bytes and visit counts taken from one execution and its local check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Priced {
    pub bytes: Vec<u8>,
    /// Native sample visits the host would skip if the return were admitted
    /// without reconstructing the field itself.
    pub compute_saving: u64,
    pub evidence: Evidence,
}

/// Reject a job this executor will not reconstruct.
pub fn validate(job: &Job) -> Result<(), Error> {
    if job.width == 0 || job.height == 0 || job.frames == 0 {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    if job.width > MAX_EDGE || job.height > MAX_EDGE || job.frames > MAX_FRAMES {
        return Err(Error::Limit("LANA reconstruction"));
    }
    if sample_count(job)? > u64::from(MAX_SAMPLES) {
        return Err(Error::Limit("LANA reconstruction"));
    }
    if matches!(job.fill, Fill::Linear { .. }) && job.frames < 2 {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    Ok(())
}

/// Uncompressed RGB8 sample bytes, with no header.
pub fn raw_rgb8_bytes(job: &Job) -> Result<u64, Error> {
    validate(job)?;
    sample_count(job)?
        .checked_mul(3)
        .ok_or(Error::Limit("LANA reconstruction"))
}

/// Reconstruct `job` with the canonical decoder.
pub fn execute(job: &Job) -> Result<Executed, Error> {
    let samples = decode_job(job)?;
    Ok(Executed {
        visits: visits_of(&samples)?,
        samples,
    })
}

/// Encode LANA-R or LANA-P. Other return forms are refused.
///
/// LANA-R is `LANAR`, version 1, width, height and frame count as little-endian
/// `u16`, then frame-major row-major RGB8. LANA-P is `LANAP`, the same prefix,
/// a kind byte (`0` constant, `1` linear), the reference RGB8, and the end
/// RGB8 when the field is linear. The timebase is not stored. The executor
/// rebuilds a field-only programme at 1/24.
pub fn encode(job: &Job, form: ReturnForm) -> Result<Vec<u8>, Error> {
    match form {
        ReturnForm::Pixels => encode_pixels(job),
        ReturnForm::Programme => encode_programme(job),
        ReturnForm::Indices | ReturnForm::Corrections | ReturnForm::Verification => {
            Err(Error::Invalid("LANA reconstruction"))
        }
    }
}

/// Decode `job` again, interpret `payload` as `form`, and compare samples.
///
/// A payload that does not parse yields `integrity_ok = false` and
/// `fidelity_ok = false` after the original field has still been decoded.
/// A payload that parses and differs in any sample yields `fidelity_ok = false`.
pub fn check(job: &Job, form: ReturnForm, payload: &[u8]) -> Result<Check, Error> {
    if !matches!(form, ReturnForm::Pixels | ReturnForm::Programme) {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    let oracle = decode_job(job)?;
    let mut decode_visits = visits_of(&oracle)?;
    let Some(returned) = interpret(form, payload)? else {
        return Ok(Check {
            fidelity_ok: false,
            integrity_ok: false,
            decode_visits,
            compare_visits: 0,
        });
    };
    let returned_samples = match returned {
        Parsed::Pixels(samples) => samples,
        Parsed::Programme(returned_job) => {
            let decoded = decode_job(&returned_job)?;
            let extra = visits_of(&decoded)?;
            decode_visits = decode_visits
                .checked_add(extra)
                .ok_or(Error::Limit("LANA reconstruction"))?;
            decoded
        }
    };
    let (fidelity_ok, compare_visits) = compare_samples(&oracle, &returned_samples)?;
    Ok(Check {
        fidelity_ok,
        integrity_ok: true,
        decode_visits,
        compare_visits,
    })
}

/// A local look at some samples of a payload. This path does not call
/// [`Decoder::decode_frame`].
///
/// `fidelity_ok` is set only when every sample was inspected and matched.
/// A witness that leaves samples uninspected is not exact fidelity, even
/// when the samples it did see matched. Inspecting every sample still costs
/// one visit per sample, which is a full reconstruction by direct gate
/// evaluation rather than a second decoder replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub fidelity_ok: bool,
    pub integrity_ok: bool,
    pub inspected: u64,
    pub samples: u64,
    pub matched: bool,
}

/// Avoided visits minus fixed cost minus verification visits.
///
/// A gain requires a strictly positive result. `fixed_cost` is transfer,
/// retention, orchestration, and duplicate work, in the same unit as the visits.
pub fn visit_net(avoided: u64, fixed_cost: u64, verification: u64) -> i128 {
    i128::from(avoided) - i128::from(fixed_cost) - i128::from(verification)
}

/// Inspect `count` samples of `payload` against the local field.
///
/// Indices are frame-major and row-major. The payload is not expanded through
/// the canonical decoder. `count` above the field size is rejected.
pub fn inspect(
    job: &Job,
    form: ReturnForm,
    payload: &[u8],
    count: u64,
) -> Result<Inspection, Error> {
    if !matches!(form, ReturnForm::Pixels | ReturnForm::Programme) {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    validate(job)?;
    let samples = sample_count(job)?;
    if count > samples {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    let Some(opened) = open_payload(form, payload)? else {
        return Ok(Inspection {
            fidelity_ok: false,
            integrity_ok: false,
            inspected: 0,
            samples,
            matched: false,
        });
    };
    if opened.samples != samples {
        return Ok(Inspection {
            fidelity_ok: false,
            integrity_ok: false,
            inspected: 0,
            samples,
            matched: false,
        });
    }
    let mut matched = true;
    for index in 0..count {
        matched &= sample_at(job, index)? == opened.sample(index)?;
    }
    Ok(Inspection {
        fidelity_ok: matched && count == samples,
        integrity_ok: true,
        inspected: count,
        samples,
        matched,
    })
}

/// Execute, encode, and check. The evidence cost is the check's visit count.
///
/// `compute_saving` is the native sample count. The check's decode visits must
/// be at least that large, which is the re-decode of the original field.
pub fn price(job: &Job, form: ReturnForm) -> Result<Priced, Error> {
    let executed = execute(job)?;
    let bytes = encode(job, form)?;
    let checked = check(job, form, &bytes)?;
    if !checked.fidelity_ok || !checked.integrity_ok || checked.decode_visits < executed.visits {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    Ok(Priced {
        evidence: Evidence {
            form,
            fidelity_ok: true,
            integrity_ok: true,
            before_deadline: true,
            resource_cost: checked.visits()?,
        },
        compute_saving: executed.visits,
        bytes,
    })
}

fn sample_at(job: &Job, index: u64) -> Result<Rgb, Error> {
    let per_frame = u64::from(job.width)
        .checked_mul(u64::from(job.height))
        .ok_or(Error::Limit("LANA reconstruction"))?;
    if per_frame == 0 {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    let tick = u32::try_from(index / per_frame).map_err(|_| Error::Limit("LANA reconstruction"))?;
    if tick >= job.frames {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    gate(job).sample(tick).map_err(from_core)
}

struct Opened<'a> {
    samples: u64,
    kind: OpenedKind<'a>,
}

enum OpenedKind<'a> {
    Pixels { body: &'a [u8] },
    Programme(Job),
}

impl Opened<'_> {
    fn sample(&self, index: u64) -> Result<Rgb, Error> {
        match self.kind {
            OpenedKind::Programme(job) => sample_at(&job, index),
            OpenedKind::Pixels { body } => {
                let start = usize::try_from(
                    index
                        .checked_mul(3)
                        .ok_or(Error::Limit("LANA reconstruction"))?,
                )
                .map_err(|_| Error::Limit("LANA reconstruction"))?;
                let pixel = body
                    .get(start..start + 3)
                    .ok_or(Error::Invalid("LANA reconstruction"))?;
                Ok([pixel[0], pixel[1], pixel[2]])
            }
        }
    }
}

fn open_payload(form: ReturnForm, payload: &[u8]) -> Result<Option<Opened<'_>>, Error> {
    let magic = match form {
        ReturnForm::Pixels => PIXEL_MARK,
        ReturnForm::Programme => PROGRAMME_MARK,
        ReturnForm::Indices | ReturnForm::Corrections | ReturnForm::Verification => {
            return Err(Error::Invalid("LANA reconstruction"));
        }
    };
    let Some((width, height, frames, mut rest)) = header(payload, magic) else {
        return Ok(None);
    };
    let shape = Job {
        width: u32::from(width),
        height: u32::from(height),
        frames: u32::from(frames),
        fill: Fill::Constant([0; 3]),
    };
    if validate(&shape).is_err() {
        return Ok(None);
    }
    let samples = sample_count(&shape)?;
    match form {
        ReturnForm::Pixels => {
            let bytes = samples
                .checked_mul(3)
                .ok_or(Error::Limit("LANA reconstruction"))?;
            if u64::try_from(rest.len()).ok() != Some(bytes) {
                return Ok(None);
            }
            Ok(Some(Opened {
                samples,
                kind: OpenedKind::Pixels { body: rest },
            }))
        }
        ReturnForm::Programme => {
            let Some(returned) = parse_programme(&mut rest, width, height, frames) else {
                return Ok(None);
            };
            Ok(Some(Opened {
                samples: sample_count(&returned)?,
                kind: OpenedKind::Programme(returned),
            }))
        }
        ReturnForm::Indices | ReturnForm::Corrections | ReturnForm::Verification => {
            Err(Error::Invalid("LANA reconstruction"))
        }
    }
}

fn header<'a>(payload: &'a [u8], magic: &[u8; 5]) -> Option<(u16, u16, u16, &'a [u8])> {
    let mut rest = payload;
    if take(&mut rest, magic.len()) != Some(magic.as_slice())
        || take(&mut rest, 1) != Some(&[VERSION])
    {
        return None;
    }
    Some((
        take_u16(&mut rest)?,
        take_u16(&mut rest)?,
        take_u16(&mut rest)?,
        rest,
    ))
}

fn sample_count(job: &Job) -> Result<u64, Error> {
    u64::from(job.width)
        .checked_mul(u64::from(job.height))
        .and_then(|pixels| pixels.checked_mul(u64::from(job.frames)))
        .ok_or(Error::Limit("LANA reconstruction"))
}

fn visits_of(samples: &[Rgb]) -> Result<u64, Error> {
    u64::try_from(samples.len()).map_err(|_| Error::Limit("LANA reconstruction"))
}

fn from_core(error: vvf_core::Error) -> Error {
    match error {
        vvf_core::Error::Limit(_) => Error::Limit("LANA reconstruction"),
        vvf_core::Error::Invalid(_) | vvf_core::Error::Unsupported(_) | vvf_core::Error::Io(_) => {
            Error::Invalid("LANA reconstruction")
        }
    }
}

fn gate(job: &Job) -> Gate {
    let (reference, kind) = match job.fill {
        Fill::Constant(colour) => (colour, GateKind::Constant),
        Fill::Linear { start, end } => (start, GateKind::Linear { end }),
    };
    Gate {
        start: 0,
        end: job.frames,
        reference,
        kind,
    }
}

fn programme(job: &Job) -> Result<Programme, Error> {
    let count = usize::try_from(u64::from(job.width) * u64::from(job.height))
        .map_err(|_| Error::Limit("LANA reconstruction"))?;
    let gate = gate(job);
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA reconstruction"))?;
    for _ in 0..count {
        pixels.push(vec![gate.clone()]);
    }
    Ok(Programme {
        width: job.width,
        height: job.height,
        timebase_num: TIMEBASE_NUM,
        timebase_den: TIMEBASE_DEN,
        frame_count: job.frames,
        pixels,
    })
}

fn decode_job(job: &Job) -> Result<Vec<Rgb>, Error> {
    validate(job)?;
    let expected = sample_count(job)?;
    let decoder = Decoder::new(programme(job)?, Limits::default()).map_err(from_core)?;
    let mut samples = Vec::new();
    let reserve = usize::try_from(expected).map_err(|_| Error::Limit("LANA reconstruction"))?;
    samples
        .try_reserve_exact(reserve)
        .map_err(|_| Error::Limit("LANA reconstruction"))?;
    let frame_pixels = u64::from(job.width) * u64::from(job.height);
    for tick in 0..job.frames {
        let frame = decoder.decode_frame(tick).map_err(from_core)?;
        if u64::try_from(frame.len()).ok() != Some(frame_pixels) {
            return Err(Error::Invalid("LANA reconstruction"));
        }
        samples.extend(frame);
    }
    if visits_of(&samples)? != expected {
        return Err(Error::Invalid("LANA reconstruction"));
    }
    Ok(samples)
}

fn write_prefix(out: &mut Vec<u8>, magic: &[u8; 5], job: &Job) -> Result<(), Error> {
    out.extend_from_slice(magic);
    out.push(VERSION);
    for value in [job.width, job.height, job.frames] {
        let narrow = u16::try_from(value).map_err(|_| Error::Limit("LANA reconstruction"))?;
        out.extend_from_slice(&narrow.to_le_bytes());
    }
    Ok(())
}

fn encode_programme(job: &Job) -> Result<Vec<u8>, Error> {
    validate(job)?;
    let mut out = Vec::new();
    write_prefix(&mut out, PROGRAMME_MARK, job)?;
    match job.fill {
        Fill::Constant(colour) => {
            out.push(0);
            out.extend_from_slice(&colour);
        }
        Fill::Linear { start, end } => {
            out.push(1);
            out.extend_from_slice(&start);
            out.extend_from_slice(&end);
        }
    }
    Ok(out)
}

fn encode_pixels(job: &Job) -> Result<Vec<u8>, Error> {
    let executed = execute(job)?;
    let mut out = Vec::new();
    write_prefix(&mut out, PIXEL_MARK, job)?;
    for sample in &executed.samples {
        out.extend_from_slice(sample);
    }
    Ok(out)
}

enum Parsed {
    Pixels(Vec<Rgb>),
    Programme(Job),
}

fn interpret(form: ReturnForm, payload: &[u8]) -> Result<Option<Parsed>, Error> {
    let magic = match form {
        ReturnForm::Pixels => PIXEL_MARK,
        ReturnForm::Programme => PROGRAMME_MARK,
        ReturnForm::Indices | ReturnForm::Corrections | ReturnForm::Verification => {
            return Err(Error::Invalid("LANA reconstruction"));
        }
    };
    let mut rest = payload;
    if take(&mut rest, magic.len()) != Some(magic.as_slice())
        || take(&mut rest, 1) != Some(&[VERSION])
    {
        return Ok(None);
    }
    let (Some(width), Some(height), Some(frames)) = (
        take_u16(&mut rest),
        take_u16(&mut rest),
        take_u16(&mut rest),
    ) else {
        return Ok(None);
    };
    match form {
        ReturnForm::Pixels => parse_pixels(&mut rest, width, height, frames)
            .map(|samples| samples.map(Parsed::Pixels)),
        ReturnForm::Programme => {
            Ok(parse_programme(&mut rest, width, height, frames).map(Parsed::Programme))
        }
        ReturnForm::Indices | ReturnForm::Corrections | ReturnForm::Verification => {
            Err(Error::Invalid("LANA reconstruction"))
        }
    }
}

fn parse_pixels(
    rest: &mut &[u8],
    width: u16,
    height: u16,
    frames: u16,
) -> Result<Option<Vec<Rgb>>, Error> {
    let shape = Job {
        width: u32::from(width),
        height: u32::from(height),
        frames: u32::from(frames),
        fill: Fill::Constant([0; 3]),
    };
    if validate(&shape).is_err() {
        return Ok(None);
    }
    let bytes = usize::try_from(raw_rgb8_bytes(&shape)?)
        .map_err(|_| Error::Limit("LANA reconstruction"))?;
    if rest.len() != bytes {
        return Ok(None);
    }
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(bytes / 3)
        .map_err(|_| Error::Limit("LANA reconstruction"))?;
    while !rest.is_empty() {
        let Some(pixel) = take(rest, 3) else {
            return Ok(None);
        };
        samples.push([pixel[0], pixel[1], pixel[2]]);
    }
    Ok(Some(samples))
}

fn parse_programme(rest: &mut &[u8], width: u16, height: u16, frames: u16) -> Option<Job> {
    let kind = take(rest, 1)?;
    let fill = match kind[0] {
        0 => Fill::Constant(take_rgb(rest)?),
        1 => Fill::Linear {
            start: take_rgb(rest)?,
            end: take_rgb(rest)?,
        },
        _ => return None,
    };
    if !rest.is_empty() {
        return None;
    }
    let job = Job {
        width: u32::from(width),
        height: u32::from(height),
        frames: u32::from(frames),
        fill,
    };
    validate(&job).ok()?;
    Some(job)
}

fn compare_samples(oracle: &[Rgb], returned: &[Rgb]) -> Result<(bool, u64), Error> {
    let compared = oracle.len().min(returned.len());
    let mut same = oracle.len() == returned.len();
    for index in 0..compared {
        same &= oracle[index] == returned[index];
    }
    Ok((
        same,
        u64::try_from(compared).map_err(|_| Error::Limit("LANA reconstruction"))?,
    ))
}

fn take<'a>(rest: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    if rest.len() < count {
        return None;
    }
    let (head, tail) = rest.split_at(count);
    *rest = tail;
    Some(head)
}

fn take_u16(rest: &mut &[u8]) -> Option<u16> {
    let bytes = take(rest, 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn take_rgb(rest: &mut &[u8]) -> Option<Rgb> {
    let bytes = take(rest, 3)?;
    Some([bytes[0], bytes[1], bytes[2]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::{
        run, BlockPlan, CostModel, ExternalPolicy, NativeLane, Plan, Quote, Response,
    };
    use crate::legology::Budget;
    use crate::orchestrator::Orchestrator;
    use crate::returns::{FidelityContract, TrustPolicy};
    use crate::rev::{Membership, Participant};
    use crate::PPM;

    fn constant_block() -> Job {
        Job {
            width: 8,
            height: 8,
            frames: 1,
            fill: Fill::Constant([12, 34, 56]),
        }
    }

    fn costs() -> CostModel {
        CostModel {
            work_per_payload_byte_ppm: u64::from(PPM),
            retention_per_payload_byte_ppm: u64::from(PPM),
            orchestration_per_offer: 1,
            orchestration_per_decision: 1,
        }
    }

    fn host() -> Orchestrator {
        Orchestrator::new(
            &[Vec::new()],
            vec![Participant {
                id: 1,
                membership: Membership::Participating,
                headroom_ppm: PPM,
                min_headroom_ppm: 0,
                quota: 1,
                in_flight: 0,
            }],
            FidelityContract::Exact,
            TrustPolicy::RefuseVerification,
            10_000,
        )
        .unwrap()
    }

    fn drive_one(plan: BlockPlan) -> crate::drive::Report {
        let mut host = host();
        run(
            &mut host,
            Plan {
                blocks: &[plan],
                budget: Budget {
                    max_bytes: 1_000_000,
                    min_saving_per_byte_ppm: 0,
                },
                costs: &costs(),
                lane: NativeLane::Cpu,
                external: ExternalPolicy::Lana,
            },
        )
        .unwrap()
    }

    #[test]
    fn an_exact_redecode_of_a_smaller_programme_does_not_exceed_its_cost() {
        let job = constant_block();
        let raw = raw_rgb8_bytes(&job).unwrap();
        let programme = price(&job, ReturnForm::Programme).unwrap();
        let pixels = price(&job, ReturnForm::Pixels).unwrap();
        assert_eq!(raw, 192);
        assert_eq!(programme.bytes.len(), 16);
        assert_eq!(pixels.bytes.len(), 12 + 192);
        assert!(programme.bytes.len() < raw as usize);
        assert!(programme.bytes.len() < pixels.bytes.len());
        assert_eq!(programme.compute_saving, 64);
        assert_eq!(programme.evidence.resource_cost, 192);
        assert!(programme.evidence.resource_cost > programme.compute_saving);

        let report = drive_one(BlockPlan {
            native_compute: programme.compute_saving,
            quotes: vec![Quote {
                form: ReturnForm::Programme,
                payload_bytes: programme.bytes.len() as u64,
                compute_saving: programme.compute_saving,
                evidence: programme.evidence,
                response: Response::Deliver,
            }],
        });
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks, 1);
        assert_eq!(report.cpu_blocks, 0);
        assert_eq!(report.avoided_work, 64);
        assert_eq!(report.verification_work, 192);
        assert_eq!(report.transfer_work, 16);
        assert_eq!(report.retention_work, 16);
        assert_eq!(report.orchestration_work, 2);
        assert_eq!(report.native_work, 0);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn raw_pixels_also_lose_once_the_return_is_checked() {
        let priced = price(&constant_block(), ReturnForm::Pixels).unwrap();
        assert_eq!(priced.compute_saving, 64);
        assert_eq!(priced.evidence.resource_cost, 128);
        let report = drive_one(BlockPlan {
            native_compute: priced.compute_saving,
            quotes: vec![Quote {
                form: ReturnForm::Pixels,
                payload_bytes: priced.bytes.len() as u64,
                compute_saving: priced.compute_saving,
                evidence: priced.evidence,
                response: Response::Deliver,
            }],
        });
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks, 1);
        assert_eq!(report.avoided_work, 64);
        assert_eq!(report.verification_work, 128);
        assert_eq!(report.transfer_work, priced.bytes.len() as u64);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_changed_programme_is_rejected_and_the_canonical_chain_finishes() {
        let job = constant_block();
        let native = execute(&job).unwrap();
        let mut bytes = encode(&job, ReturnForm::Programme).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        let checked = check(&job, ReturnForm::Programme, &bytes).unwrap();
        assert!(!checked.fidelity_ok);
        assert!(checked.integrity_ok);
        assert_eq!(checked.decode_visits, 128);
        assert_eq!(checked.compare_visits, 64);
        let report = drive_one(BlockPlan {
            native_compute: native.visits,
            quotes: vec![Quote {
                form: ReturnForm::Programme,
                payload_bytes: bytes.len() as u64,
                compute_saving: native.visits,
                evidence: Evidence {
                    form: ReturnForm::Programme,
                    fidelity_ok: checked.fidelity_ok,
                    integrity_ok: checked.integrity_ok,
                    before_deadline: true,
                    resource_cost: checked.visits().unwrap(),
                },
                response: Response::Deliver,
            }],
        });
        assert!(report.frame_admitted);
        assert_eq!(report.rejected_returns, 1);
        assert_eq!(report.lana_blocks, 0);
        assert_eq!(report.cpu_blocks, 1);
        assert_eq!(report.native_work, 64);
        assert_eq!(report.avoided_work, 0);
        assert_eq!(report.verification_work, 192);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_linear_field_round_trips_through_both_return_forms() {
        let job = Job {
            width: 2,
            height: 2,
            frames: 4,
            fill: Fill::Linear {
                start: [0, 0, 0],
                end: [255, 0, 0],
            },
        };
        let executed = execute(&job).unwrap();
        assert_eq!(executed.visits, 16);
        assert_eq!(&executed.samples[..4], &[[0, 0, 0]; 4]);
        assert_eq!(&executed.samples[12..], &[[255, 0, 0]; 4]);
        let programme = encode(&job, ReturnForm::Programme).unwrap();
        let pixels = encode(&job, ReturnForm::Pixels).unwrap();
        assert_eq!(programme.len(), 19);
        assert!(programme.len() < raw_rgb8_bytes(&job).unwrap() as usize);
        for (form, payload) in [
            (ReturnForm::Programme, programme),
            (ReturnForm::Pixels, pixels),
        ] {
            let checked = check(&job, form, &payload).unwrap();
            assert!(checked.fidelity_ok);
            assert!(checked.integrity_ok);
            assert!(checked.decode_visits >= executed.visits);
        }
    }

    #[test]
    fn an_unreadable_payload_still_pays_for_the_original_decode() {
        let job = constant_block();
        let checked = check(&job, ReturnForm::Programme, &[]).unwrap();
        assert!(!checked.fidelity_ok);
        assert!(!checked.integrity_ok);
        assert_eq!(checked.decode_visits, 64);
        assert_eq!(checked.compare_visits, 0);
    }

    #[test]
    fn bounds_and_unimplemented_forms_are_refused() {
        let job = constant_block();
        assert!(matches!(
            validate(&Job { width: 0, ..job }),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            validate(&Job { width: 65, ..job }),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            validate(&Job { frames: 5, ..job }),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            validate(&Job {
                width: 64,
                height: 64,
                frames: 2,
                ..job
            }),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            validate(&Job {
                frames: 1,
                fill: Fill::Linear {
                    start: [0; 3],
                    end: [1; 3],
                },
                ..job
            }),
            Err(Error::Invalid(_))
        ));
        let accepted = Job {
            width: 64,
            height: 64,
            frames: 1,
            fill: Fill::Constant([1, 2, 3]),
        };
        assert_eq!(execute(&accepted).unwrap().visits, 4096);
        for form in [
            ReturnForm::Indices,
            ReturnForm::Corrections,
            ReturnForm::Verification,
        ] {
            assert!(matches!(encode(&job, form), Err(Error::Invalid(_))));
            assert!(matches!(check(&job, form, &[]), Err(Error::Invalid(_))));
            assert!(matches!(price(&job, form), Err(Error::Invalid(_))));
            assert!(matches!(
                inspect(&job, form, &[], 0),
                Err(Error::Invalid(_))
            ));
        }
    }

    #[test]
    fn the_programme_ledger_leaves_thirty_visits_and_exact_coverage_does_not_fit() {
        let job = constant_block();
        let programme = price(&job, ReturnForm::Programme).unwrap();
        let fixed = 16 + 16 + 2;
        assert_eq!(programme.bytes.len(), 16);
        assert_eq!(
            raw_rgb8_bytes(&job).unwrap() / u64::try_from(programme.bytes.len()).unwrap(),
            12
        );
        assert_eq!(visit_net(64, fixed, 192), -162);
        assert_eq!(192 + fixed, 226);
        assert_eq!(visit_net(64, fixed, 0), 30);
        assert!(visit_net(64, fixed, 29) > 0);
        assert_eq!(visit_net(64, fixed, 30), 0);
        assert!(visit_net(64, fixed, 64) < 0);
        let full = inspect(&job, ReturnForm::Programme, &programme.bytes, 64).unwrap();
        assert!(full.fidelity_ok);
        assert!(full.matched);
        assert_eq!(full.inspected, 64);
        assert!(visit_net(64, fixed, full.inspected) < 0);
    }

    #[test]
    fn a_partial_witness_fits_the_room_and_does_not_admit() {
        let job = constant_block();
        let bytes = encode(&job, ReturnForm::Programme).unwrap();
        let seen = inspect(&job, ReturnForm::Programme, &bytes, 29).unwrap();
        assert!(seen.matched);
        assert!(!seen.fidelity_ok);
        assert_eq!(seen.inspected, 29);
        assert!(visit_net(64, 34, seen.inspected) > 0);
        let report = drive_one(BlockPlan {
            native_compute: 64,
            quotes: vec![Quote {
                form: ReturnForm::Programme,
                payload_bytes: bytes.len() as u64,
                compute_saving: 64,
                evidence: Evidence {
                    form: ReturnForm::Programme,
                    fidelity_ok: seen.fidelity_ok,
                    integrity_ok: seen.integrity_ok,
                    before_deadline: true,
                    resource_cost: seen.inspected,
                },
                response: Response::Deliver,
            }],
        });
        assert!(report.frame_admitted);
        assert_eq!(report.rejected_returns, 1);
        assert_eq!(report.lana_blocks, 0);
        assert_eq!(report.cpu_blocks, 1);
        assert_eq!(report.native_work, 64);
        assert_eq!(report.avoided_work, 0);
        assert_eq!(report.verification_work, 29);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_pixel_outside_the_witness_can_change_without_failing_the_match() {
        let job = constant_block();
        let mut bytes = encode(&job, ReturnForm::Pixels).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        let partial = inspect(&job, ReturnForm::Pixels, &bytes, 29).unwrap();
        assert!(partial.integrity_ok);
        assert!(partial.matched);
        assert!(!partial.fidelity_ok);
        let full = inspect(&job, ReturnForm::Pixels, &bytes, 64).unwrap();
        assert!(!full.matched);
        assert!(!full.fidelity_ok);
        assert_eq!(full.inspected, 64);
    }

    #[test]
    fn the_executor_names_the_decoder_and_not_the_network_crate() {
        let manifest = include_str!("../Cargo.toml");
        assert!(manifest.contains("vvf-core"));
        assert!(manifest.contains("vvf-decoder"));
        assert!(!manifest.contains("vvf-network"));
        assert!(!manifest.contains("mesut"));
        assert!(!manifest.contains("acceleration"));
    }
}
