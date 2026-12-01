//! Durable checkpoint records for coordinator recovery. Pure byte facts.
//!
//! A checkpoint record states exactly one fact: "this coordinator verified
//! this assignment's result (digest) for this task". Records are explicitly
//! byte-encoded, big-endian, one exact length per kind, and versioned. No
//! media parsing, no trust and no timestamps happen here: coordinator clocks
//! are volatile and must never be persisted, matching the leases.rs clock
//! rule, so a replay restores acceptance order and identity, never any
//! wall-clock meaning.
//!
//! Boundaries, stated plainly:
//! - Records do not authenticate workers; assignment identity is not a
//!   credential. The peer must be authenticated separately before any record
//!   is written or accepted.
//! - `result_digest` is recorded metadata, not proof. The coordinator
//!   verified the payload before acceptance; the record alone never
//!   re-verifies anything.
//! - Attempt counters for INCOMPLETE tasks are not durable, so after
//!   recovery a re-dispatched task restarts at attempt 1. A stale pre-crash
//!   result for such a task could then be accepted if it passes source
//!   verification; this is an accepted boundary, not an oversight.
//! - A restored coordinator trusts only its own durable journal. Volatile
//!   state — lease deadlines, live worker processes and in-memory result
//!   payload bytes — is not part of any record and is never restored.
use crate::distributed::{TaskGraph, TaskId};
use crate::leases::{Assignment, JobId, WorkerId};
use std::collections::BTreeSet;
use vvf_core::Error;

/// The only coupling point to the durability primitive; the integrator
/// implements this for the journal. Returns records in append order.
pub trait RecordSource {
    fn replay_records(&self) -> Result<Vec<Vec<u8>>, vvf_core::Error>;
}

/// Layout version. Any layout change must bump this and reject older records.
pub const RECORD_VERSION: u16 = 1;

const HEADER_BYTES: usize = 3;
const JOB_BYTES: usize = 16;
const WORKER_BYTES: usize = 16;
const DIGEST_BYTES: usize = 32;
const TASK_BYTES: usize = 8;
const ATTEMPT_BYTES: usize = 8;
const OPENED_BYTES: usize = HEADER_BYTES + JOB_BYTES;
const VERIFIED_BYTES: usize =
    HEADER_BYTES + JOB_BYTES + TASK_BYTES + WORKER_BYTES + ATTEMPT_BYTES + DIGEST_BYTES;
const KIND_JOB_OPENED: u8 = 1;
const KIND_TASK_VERIFIED: u8 = 2;
const KIND_JOB_CLOSED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointRecord {
    /// First record of every job journal; fixes the job identity.
    JobOpened { job: JobId },
    /// One verified task completion. `result_digest` is the digest of the
    /// accepted canonical result payload; it is metadata, not proof.
    TaskVerified {
        job: JobId,
        task: TaskId,
        worker: WorkerId,
        attempt: u64,
        result_digest: [u8; 32],
    },
    /// Final record; no task may be verified afterwards.
    JobClosed { job: JobId },
}

fn exact<const N: usize>(bytes: &[u8]) -> Result<[u8; N], Error> {
    bytes
        .try_into()
        .map_err(|_| Error::Invalid("DX checkpoint length"))
}

impl CheckpointRecord {
    /// Explicit big-endian layout, one exact length per kind:
    /// u16 RECORD_VERSION (BE) || u8 kind (1|2|3) || body:
    /// - kind 1: job[16] (19 bytes total)
    /// - kind 2: job[16] || task u64 BE || worker[16] || attempt u64 BE ||
    ///   digest[32] (83 bytes total)
    /// - kind 3: job[16] (19 bytes total)
    pub fn encode(&self) -> Vec<u8> {
        match *self {
            Self::JobOpened { job } => {
                let mut bytes = Vec::with_capacity(OPENED_BYTES);
                bytes.extend_from_slice(&RECORD_VERSION.to_be_bytes());
                bytes.push(KIND_JOB_OPENED);
                bytes.extend_from_slice(&job);
                bytes
            }
            Self::TaskVerified {
                job,
                task,
                worker,
                attempt,
                result_digest,
            } => {
                let mut bytes = Vec::with_capacity(VERIFIED_BYTES);
                bytes.extend_from_slice(&RECORD_VERSION.to_be_bytes());
                bytes.push(KIND_TASK_VERIFIED);
                bytes.extend_from_slice(&job);
                bytes.extend_from_slice(&task.to_be_bytes());
                bytes.extend_from_slice(&worker);
                bytes.extend_from_slice(&attempt.to_be_bytes());
                bytes.extend_from_slice(&result_digest);
                bytes
            }
            Self::JobClosed { job } => {
                let mut bytes = Vec::with_capacity(OPENED_BYTES);
                bytes.extend_from_slice(&RECORD_VERSION.to_be_bytes());
                bytes.push(KIND_JOB_CLOSED);
                bytes.extend_from_slice(&job);
                bytes
            }
        }
    }

    /// Exact-length decode; wrong version/kind/length is Invalid. All lengths
    /// are checked before any field is extracted.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_BYTES {
            return Err(Error::Invalid("DX checkpoint truncated"));
        }
        if u16::from_be_bytes([bytes[0], bytes[1]]) != RECORD_VERSION {
            return Err(Error::Invalid("DX checkpoint version"));
        }
        match bytes[2] {
            KIND_JOB_OPENED | KIND_JOB_CLOSED => {
                if bytes.len() != OPENED_BYTES {
                    return Err(Error::Invalid("DX checkpoint length"));
                }
                let job = exact::<JOB_BYTES>(&bytes[HEADER_BYTES..OPENED_BYTES])?;
                if bytes[2] == KIND_JOB_OPENED {
                    Ok(Self::JobOpened { job })
                } else {
                    Ok(Self::JobClosed { job })
                }
            }
            KIND_TASK_VERIFIED => {
                if bytes.len() != VERIFIED_BYTES {
                    return Err(Error::Invalid("DX checkpoint length"));
                }
                let job = exact::<JOB_BYTES>(&bytes[HEADER_BYTES..HEADER_BYTES + JOB_BYTES])?;
                let task = u64::from_be_bytes(exact(
                    &bytes[HEADER_BYTES + JOB_BYTES..HEADER_BYTES + JOB_BYTES + TASK_BYTES],
                )?);
                let worker = exact::<WORKER_BYTES>(
                    &bytes[HEADER_BYTES + JOB_BYTES + TASK_BYTES
                        ..HEADER_BYTES + JOB_BYTES + TASK_BYTES + WORKER_BYTES],
                )?;
                let attempt = u64::from_be_bytes(exact(
                    &bytes[HEADER_BYTES + JOB_BYTES + TASK_BYTES + WORKER_BYTES
                        ..HEADER_BYTES + JOB_BYTES + TASK_BYTES + WORKER_BYTES + ATTEMPT_BYTES],
                )?);
                let result_digest = exact::<DIGEST_BYTES>(
                    &bytes[HEADER_BYTES + JOB_BYTES + TASK_BYTES + WORKER_BYTES + ATTEMPT_BYTES
                        ..VERIFIED_BYTES],
                )?;
                Ok(Self::TaskVerified {
                    job,
                    task,
                    worker,
                    attempt,
                    result_digest,
                })
            }
            _ => Err(Error::Invalid("DX checkpoint kind")),
        }
    }
}

/// One recovered, verified task with its accepted assignment identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveredResult {
    pub assignment: Assignment,
    pub result_digest: [u8; 32],
}

#[derive(Clone, Debug)]
pub struct RecoveredJob {
    pub job: JobId,
    /// In recorded (acceptance) order, which respects dependency order.
    pub verified: Vec<RecoveredResult>,
    pub closed: bool,
}

impl RecoveredJob {
    /// The accepted result for one task, if it was verified before the crash.
    pub fn verified_for(&self, task: TaskId) -> Option<&RecoveredResult> {
        self.verified
            .iter()
            .find(|result| result.assignment.task == task)
    }
}

/// Validates a record sequence against a graph and job identity and rebuilds
/// recovered state. Validation (all failures are Invalid, with `DX ` prefixes):
/// - records may not be empty; first must be JobOpened for `job`; every later
///   record must carry the same job;
/// - JobOpened may appear only once; JobClosed only once and only last;
/// - a TaskVerified after JobClosed is Invalid;
/// - task must exist in the graph; attempt must be nonzero (worker convention);
/// - prerequisites: every dependency of the task must already be verified
///   earlier in the sequence (a simulated complete set is advanced in order);
/// - a task may be verified only once.
///
/// The graph is not mutated; this is a pure validation/replay.
pub fn replay(records: &[Vec<u8>], graph: &TaskGraph, job: JobId) -> Result<RecoveredJob, Error> {
    let mut records = records.iter();
    let first = records
        .next()
        .ok_or(Error::Invalid("DX empty checkpoint records"))?;
    match CheckpointRecord::decode(first)? {
        CheckpointRecord::JobOpened { job: opened } if opened == job => {}
        _ => return Err(Error::Invalid("DX checkpoint must open with its job")),
    }
    let known: BTreeSet<TaskId> = graph.canonical_order().iter().copied().collect();
    let mut execution = graph.execution();
    let mut done = BTreeSet::new();
    let mut verified = Vec::new();
    let mut closed = false;
    for record in records {
        match CheckpointRecord::decode(record)? {
            CheckpointRecord::JobOpened { job: reopened } if reopened == job => {
                return Err(Error::Invalid("DX checkpoint reopened job"));
            }
            CheckpointRecord::JobOpened { .. } => {
                return Err(Error::Invalid("DX checkpoint job mismatch"));
            }
            CheckpointRecord::JobClosed { job: closed_job } => {
                if closed_job != job {
                    return Err(Error::Invalid("DX checkpoint job mismatch"));
                }
                if closed {
                    return Err(Error::Invalid("DX checkpoint already closed"));
                }
                closed = true;
            }
            CheckpointRecord::TaskVerified {
                job: record_job,
                task,
                worker,
                attempt,
                result_digest,
            } => {
                if record_job != job {
                    return Err(Error::Invalid("DX checkpoint job mismatch"));
                }
                if closed {
                    return Err(Error::Invalid("DX checkpoint task after close"));
                }
                if attempt == 0 {
                    return Err(Error::Invalid("DX checkpoint zero attempt"));
                }
                if !known.contains(&task) {
                    return Err(Error::Invalid("DX unknown task"));
                }
                if done.contains(&task) {
                    return Err(Error::Invalid("DX checkpoint duplicate verification"));
                }
                if !execution.ready().iter().any(|ready| ready.id == task) {
                    return Err(Error::Invalid("DX incomplete prerequisites"));
                }
                done.insert(task);
                execution.mark_verified(task)?;
                verified.push(RecoveredResult {
                    assignment: Assignment {
                        job,
                        task,
                        worker,
                        attempt,
                    },
                    result_digest,
                });
            }
        }
    }
    Ok(RecoveredJob {
        job,
        verified,
        closed,
    })
}
