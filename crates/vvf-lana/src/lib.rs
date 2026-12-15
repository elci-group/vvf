// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Local Area Network Acceleration (LANA) research crate.
//!
//! LANA offers deterministic reconstruction to other consented machines on the
//! local network. This crate decides which blocks may be offered, in which
//! direction, and which returned work is admissible. It does not open sockets
//! or replace the canonical decoder.
//!
//! # Independence
//!
//! An offer, an in-flight transfer, a disconnection, or a failed check never
//! defers native reconstruction. Native CPU and GPU work proceeds as though
//! LANA and GBR were absent until an independently checked result has been
//! published. The first published admissible reconstruction wins. A later
//! result is a duplicate. Delegated verification does not remove reconstruction.
//! The production decoder does not call this crate.
//!
//! # What is priced
//!
//! The household projection in [`hypothetical`] is an arithmetic illustration
//! with a caller-supplied efficiency factor. It is not a benchmark.
//! [`drive`] finishes one queue and compares savings with transfer,
//! verification, retention, orchestration, and duplicate cost. A positive
//! ledger is not a measurement and does not admit LANA into playback.
//! [`reconstruct`] can supply those units from a bounded canonical decode.
//! Exact admission decodes the field again, so the check spends at least the
//! sample visits the return claims to avoid. A witness that leaves samples
//! uninspected is not exact fidelity. [`brick`] times one constant brick
//! with the canonical container and decoder. That clock is wall time of one
//! process, not a hardware cycle counter and not a household measurement.
//! [`structure`] compares a private programme with the host field without
//! decoding it. A match still leaves the output buffer to be painted, and a
//! quote that omits that paint is refused. [`samples`] times a samples-coded
//! window as an expansion into raw gates and a later paint. Checking that
//! file by expanding it again does not remove the expansion. A matching
//! file checksum does not admit the picture. The samples clock also times
//! a direct frame decode beside the raw-gate expansion. A request for the
//! last frame of that window still walks the frames before it.
//! [`horizon`] keeps that open segment with the host and offers only later
//! segments, each of which starts at its own key.

#![forbid(unsafe_code)]

pub mod admit;
pub mod bandwidth;
pub mod brick;
pub mod drive;
pub mod horizon;
pub mod hypothetical;
pub mod legology;
pub mod orchestrator;
pub mod reconstruct;
pub mod returns;
pub mod rev;
pub mod samples;
pub mod schedule;
pub mod structure;

/// One million. Shares, headroom, and efficiency are counts of millionths.
pub const PPM: u32 = 1_000_000;

/// At most this many blocks in one LANA queue.
pub const MAX_BLOCKS: usize = 4096;

/// At most this many predecessors on one block.
pub const MAX_PREDECESSORS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Limit(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(text) => write!(f, "invalid LANA: {text}"),
            Self::Limit(text) => write!(f, "LANA limit: {text}"),
        }
    }
}

impl std::error::Error for Error {}
