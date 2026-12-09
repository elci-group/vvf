// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded TDQB-1 harness.
//!
//! The profiles here are experimental measurements. They do not change the
//! normative encoder, decoder, or bitstream. Production verification stays
//! where it is: `verify_brick` still rejects a brick that misses its error
//! bound, and scene parsers still check the CRC-32 trailer.
#![forbid(unsafe_code)]

pub mod census;
pub mod digest;
pub mod ees;
pub mod faults;
pub mod generate;
pub mod invariants;
pub mod planner;
pub mod primitives;
pub mod profiles;
pub mod qualify;
pub mod snapshot;

pub use vvf_core::Error;
