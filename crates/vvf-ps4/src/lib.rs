// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF decoder shaped to a PlayStation 4 title.
//!
//! [`Ps4Decoder`] reconstructs a VVF file with the canonical decoder and
//! packs each frame as an opaque BGRA8 scanout. A base console accepts
//! pictures up to 1920×1080. A Pro console accepts pictures up to
//! 3840×2160. The title's byte budget and worker count cannot exceed the
//! published game-memory pool or the seven cores a title may use.
//!
//! This crate does not link a console SDK and does not build a console
//! executable. The arithmetic is the canonical integer decoder, so a frame
//! matches that decoder on this machine. Nothing here was timed on a console.
//! A console build of this same code would target Jaguar (`btver2`) and
//! would still contain no explicit SIMD.
//!
//! The production decoder does not depend on this crate.

#![forbid(unsafe_code)]

mod budget;
mod decode;
mod host;
mod scanout;

pub use budget::{Account, Budget};
pub use decode::Ps4Decoder;
pub use host::{Host, Kind};
pub use scanout::{Frame, BYTES_PER_PIXEL, ROW_ALIGN};
pub use vvf_core::Error;
