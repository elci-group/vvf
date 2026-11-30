// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact full-clip dot demotion, retaining the complete-file native reference.
use vvf_core::{
    hdls::{programme_bytes, HybridField},
    Error, Limits, Scene,
};

/// The source stays borrowed; cloned line payload and conversion arrays are
/// admitted against the candidate's assigned memory budget before cloning.
/// This first expert deliberately rejects gain, modulation and motion scenes.
pub fn compile_hybrid(
    scene: &Scene,
    limits: &Limits,
    reference_bytes: usize,
) -> Result<Option<Vec<u8>>, Error> {
    if scene.gain.is_some() || scene.modulation.is_some() || !scene.motion.is_empty() {
        return Err(Error::Unsupported("HDLS scene layers"));
    }
    scene.validate(limits)?;
    let source_bytes = programme_bytes(&scene.field)?;
    // Includes conversion, encode buffers, parsed validation copy and all
    // CRC/validation/equality traversals. Source memory is owned by the caller.
    let memory_bound = source_bytes
        .checked_mul(6)
        .and_then(|n| n.checked_add(4096))
        .ok_or(Error::Limit("HDLS candidate residency"))?;
    if memory_bound > limits.max_output_bytes {
        return Err(Error::Limit("HDLS candidate residency"));
    }
    let work_bound = source_bytes
        .checked_mul(128)
        .and_then(|n| n.checked_add(4096))
        .ok_or(Error::Limit("HDLS candidate work"))?;
    if work_bound > limits.max_work {
        return Err(Error::Limit("HDLS candidate work"));
    }
    let field = HybridField::from_programme(scene.field.clone(), limits)?;
    // A dense baseline with no dots cannot offer useful spatial residency.
    if field.line_pixels.len() == field.dots.len() {
        return Ok(None);
    }
    let bytes = vvf_container::hdls::encode_hybrid(&field, limits)?;
    if bytes.len() >= reference_bytes {
        return Ok(None);
    }
    let parsed = vvf_container::hdls::parse_hybrid(&bytes, limits)?;
    // Structural equality is stronger than sampled verification here: constant
    // RGB values and every dynamic gate/payload survive exactly, with unchanged
    // tick arithmetic. No inferred or approximate value is introduced.
    if parsed != field {
        return Err(Error::Invalid("HDLS candidate reconstruction"));
    }
    Ok(Some(bytes))
}
