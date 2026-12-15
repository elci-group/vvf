//! Deterministic compiler comparison for GBR-003 Phase C.
//!
//! [`native_field`] records one `vvf_compiler::compile` call in `plan_ns`.
//! That figure is not a 30-iteration sample. The caller times
//! [`vvf_decoder::Decoder::decode_frame`] on the returned programme.
//! Encoding uses the same lossless options as `gbr_e`: exact, piecewise
//! search off, and the segment length equal to the frame count.
//! `encode_coded` may re-plan. This module does not admit output and does
//! not call a provider.

use std::time::Instant;

use vvf_compiler::{coded::encode_coded, CompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_core::{Error, Limits, Programme, Scene, Video};

pub struct NativeField {
    pub programme: Programme,
    pub programme_bytes: usize,
    pub file_bytes: usize,
    pub samples_bytes: usize,
    pub plan_ns: u128,
    /// One compile. Not a warmed median.
    pub plan_is_single_shot: bool,
    pub pixels: usize,
    pub gates: usize,
}

pub fn native_field(video: &Video) -> Result<NativeField, Error> {
    let limits = Limits::default();
    video.validate(&limits)?;
    let started = Instant::now();
    let programme = vvf_compiler::compile(video, &lossless_options(video.frames.len()), &limits)?;
    let plan_ns = started.elapsed().as_nanos();
    let pixels = programme.pixels.len();
    let gates = programme.pixels.iter().map(|schedule| schedule.len()).sum();
    let scene = field_only(programme.clone());
    let programme_bytes = encode_programme(&scene, &limits)?.len();
    let samples_bytes = encode_samples(video, &limits)?.len();
    let file_bytes = encode_coded(&scene, Some(video), &limits)?.len();
    Ok(NativeField {
        programme,
        programme_bytes,
        file_bytes,
        samples_bytes,
        plan_ns,
        plan_is_single_shot: true,
        pixels,
        gates,
    })
}

fn lossless_options(frames: usize) -> CompileOptions {
    CompileOptions {
        max_error: 0,
        piecewise: false,
        max_segment_frames: frames,
        ..CompileOptions::default()
    }
}

fn field_only(field: Programme) -> Scene {
    Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}
