// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental internal reconstruction plans. This module does not define a wire format.

pub mod builder;
#[cfg(not(feature = "mesut"))]
pub(crate) mod lower;
pub mod plan;
pub mod source;

/// Opt-in implementation for eligible constant fields in the serial decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconstructionMode {
    Off,
    Direct,
    Plan,
}
