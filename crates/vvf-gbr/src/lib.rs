//! Offline GBR research primitives. No network or presentation-buffer access.
//!
//! [`sandbox`] and [`verification`] are the admission path. They still refuse a
//! frame above 1024². [`experimental`] is the GBR-003 measurement profile and
//! does not admit output. [`v3`] hashes reconstructed regions for the Phase B
//! prototype and does not replace [`verification`]. [`ir2`] is an experimental
//! reconstruction language: [`protocol::parse_candidate`] does not accept it.
//! [`native`] compiles a field with the deterministic compiler for comparison.
//! Neither admits output. [`scheduler`] records an obligation label.
//! [`scheduler::Obligation::mark_admitted`] clears that local flag and does not
//! call [`verification`].
#![forbid(unsafe_code)]

pub mod experimental;
pub mod gbr_e;
pub mod ir2;
pub mod native;
pub mod periodic;
pub mod protocol;
pub mod sandbox;
pub mod scheduler;
pub mod v3;
pub mod verification;

pub use vvf_core::Error;
