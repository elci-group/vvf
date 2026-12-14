//! Offline GBR-002 research primitives. No network or presentation-buffer access.
#![forbid(unsafe_code)]

pub mod protocol;
pub mod sandbox;
pub mod scheduler;
pub mod verification;

pub use vvf_core::Error;
