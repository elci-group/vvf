//! Rebuilds coordinator state after a restart. This restores FACTS (which
//! assignments were accepted); it cannot restore volatile lease deadlines,
//! worker processes or the in-memory result payload bytes.
//!
//! A restored coordinator trusts only its own durable journal: replay
//! validates every record against the planner-owned graph and job identity
//! before anything is committed. Assignment identity remains metadata, not a
//! credential, and lease deadlines are re-derived from the new coordinator
//! clock as fresh work is dispatched.
//!
//! Attempt counters for INCOMPLETE tasks are not durable, so after recovery a
//! re-dispatched task restarts at attempt 1. A stale pre-crash result for
//! such a task could be accepted if it passes source verification; this is an
//! accepted boundary, not an oversight.
use crate::checkpoint::{RecordSource, RecoveredJob};
use crate::distributed::TaskGraph;
use crate::leases::{JobId, LeaseCoordinator};
use vvf_core::Error;

/// Restores every recovered verification into the coordinator in recorded
/// order, returning how many were newly restored (duplicates do not count).
/// Stops at the first failure without partial commitment beyond the failing
/// record (each restore_verified is individually atomic).
pub fn restore_coordinator(
    coordinator: &mut LeaseCoordinator<'_>,
    recovered: &RecoveredJob,
) -> Result<usize, Error> {
    let mut restored = 0usize;
    for result in &recovered.verified {
        if coordinator.restore_verified(result.assignment)? {
            restored += 1;
        }
    }
    Ok(restored)
}

/// Opens a record source, replays and validates against the graph, and
/// returns the recovered job. Generic so the durability primitive is injected
/// (the integrator implements RecordSource for the journal).
pub fn recover_job(
    source: &impl RecordSource,
    graph: &TaskGraph,
    job: JobId,
) -> Result<RecoveredJob, Error> {
    let records = source.replay_records()?;
    crate::checkpoint::replay(&records, graph, job)
}
