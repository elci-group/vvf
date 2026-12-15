// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Returned-work forms. Payload bytes are accounting inputs from the host.
//! This module does not carry pixel buffers.

/// How a remote participant returns work.
///
/// `LANA-C` is corrective and is admissible only under an explicit approximate
/// contract. `LANA-V` is delegated verification and never reconstructs pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReturnForm {
    /// LANA-R: reconstructed pixels.
    Pixels,
    /// LANA-P: a compact reconstruction programme.
    Programme,
    /// LANA-I: indices and intermediate state.
    Indices,
    /// LANA-C: corrective indices for an approximate contract.
    Corrections,
    /// LANA-V: a verification verdict. Reconstruction stays on the canonical chain.
    Verification,
}

impl ReturnForm {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Pixels => "LANA-R",
            Self::Programme => "LANA-P",
            Self::Indices => "LANA-I",
            Self::Corrections => "LANA-C",
            Self::Verification => "LANA-V",
        }
    }

    /// Whether admitting this form can remove a reconstruction obligation.
    pub const fn reconstructs(self) -> bool {
        !matches!(self, Self::Verification)
    }
}

/// Fidelity the local verifier is required to enforce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FidelityContract {
    Exact,
    /// `max_error` is the host's bound. The verifier sets the fidelity flag.
    Approximate {
        max_error: u8,
    },
}

/// Whether a participant may be trusted with delegated verification.
///
/// Discovery and reconstruction returns do not become trusted by this flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustPolicy {
    RefuseVerification,
    AllowVerification,
}
