// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-two finite shared-function templates and opaque translation caches.
//!
//! This root keeps the public scene API and the wire-version dispatch. The
//! submodules split the codec by concern:
//! - `header`: shared magic/version/metadata framing and CRC trailer checks;
//! - `dictionary`/`dictionary_read`: shared-function template planning and
//!   writing, then table decoding and reference expansion;
//! - `search`: baseline encoding and optional v3/v6 candidate admission;
//! - `encode`/`accounting`/`write`: exact-size field scene emission;
//! - `parse`/`pixels`: field scene (v2/v3/v6) decoding;
//! - `motion`: opaque translation cache records;
//! - `modulated`/`unwrap`: the version-four modulation wrapper.
use crate::add;
use vvf_core::{Error, Limits, Scene};

mod accounting;
mod dictionary;
mod dictionary_read;
mod encode;
mod header;
mod modulated;
mod motion;
mod parse;
mod pixels;
mod search;
mod unwrap;
mod write;

#[derive(Clone, Copy, Debug)]
pub struct EncodeOptions {
    pub shared_functions: bool,
    pub subspacing: bool,
    /// Rectangular SS-R region candidates (version 14). Ignored whenever
    /// `subspacing` is off.
    pub regions: bool,
    /// Scene-scoped axis-aligned colour-space contraction (version 6). Emitted
    /// v6 files always contract; this switch only gates candidate pursuit.
    pub dcss: bool,
    /// Scene-scope null reference omission (version 6).
    pub null_classing: bool,
}
impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            shared_functions: true,
            subspacing: true,
            regions: true,
            dcss: true,
            null_classing: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContainerStats {
    pub zones: usize,
    pub zone_bytes: usize,
    pub wire_version: u16,
    pub dictionary_entries: usize,
    pub dictionary_bytes: usize,
    pub dictionary_references: usize,
    pub motion_caches: usize,
    pub motion_bytes: usize,
    pub subspace_rows: usize,
    pub subspace_regions: usize,
    pub subspace_bytes: usize,
    pub modulation_curves: usize,
    pub modulation_bytes: usize,
    pub gain_knots: usize,
    pub gain_bytes: usize,
    /// Version-sixteen regional gain groups (regions only; the default group
    /// is not counted) and the wrapper bytes beyond the embedded base.
    pub regional_groups: usize,
    pub regional_bytes: usize,
    pub dcss_bytes: usize,
    pub null_references: usize,
}

pub(super) struct Work {
    used: usize,
    limit: usize,
}
impl Work {
    pub(super) fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.used = add(self.used, amount)?;
        if self.used > self.limit {
            return Err(Error::Limit("scene container work"));
        }
        Ok(())
    }
}

/// Choose an exact v3 SS-1 candidate only if it beats the complete v1/v2 file.
/// Sharing stores normalized functions; pixel gate ownership stays unchanged.
/// Version-6 scene colour-space contraction and null references follow the
/// same never-bigger admission over complete encoded files.
pub fn encode_scene(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    if let Some(regional) = &scene.regional_gain {
        return super::regional_gain::encode(scene, regional, options, limits);
    }
    if let Some(gain) = &scene.gain {
        return super::gain::encode(scene, gain, options, limits);
    }
    if let Some(modulation) = &scene.modulation {
        return modulated::encode_modulated(scene, modulation, options, limits);
    }
    scene.validate(limits)?;
    search::encode_scene_base(scene, options, limits)
}

/// Encode only the established field/modulation/motion representation. The
/// caller has already validated any outer scene-wide gain curve.
pub(super) fn encode_scene_unvalidated(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    if let Some(modulation) = &scene.modulation {
        modulated::encode_modulated_unvalidated(scene, modulation, options, limits)
    } else {
        search::encode_scene_base(scene, options, limits)
    }
}

pub fn parse_scene(bytes: &[u8], limits: &Limits) -> Result<Scene, Error> {
    parse_with_stats(bytes, limits).map(|(scene, _)| scene)
}
pub fn inspect_scene(bytes: &[u8], limits: &Limits) -> Result<ContainerStats, Error> {
    parse_with_stats(bytes, limits).map(|(_, stats)| stats)
}

pub(crate) fn parse_with_stats(
    bytes: &[u8],
    limits: &Limits,
) -> Result<(Scene, ContainerStats), Error> {
    if bytes.get(4..6) == Some(&super::coded::CODED_VERSION.to_le_bytes()) {
        return super::coded::parse(bytes, limits);
    }
    if bytes.get(4..6) == Some(&7u16.to_le_bytes()) {
        return super::zonal::parse_zonal(bytes, limits);
    }
    if bytes.get(4..6) == Some(&16u16.to_le_bytes()) {
        return super::regional_gain::parse(bytes, limits);
    }
    if bytes.get(4..6) == Some(&5u16.to_le_bytes()) {
        return super::gain::parse(bytes, limits, parse_with_stats);
    }
    if bytes.get(4..6) == Some(&4u16.to_le_bytes()) {
        return unwrap::parse_v4(bytes, limits);
    }
    if bytes.get(4..6) == Some(&1u16.to_le_bytes()) {
        let field = super::parse(bytes, limits)?;
        return Ok((
            Scene {
                field,
                modulation: None,
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            },
            ContainerStats {
                wire_version: 1,
                ..ContainerStats::default()
            },
        ));
    }
    parse::parse_field_scene(bytes, limits)
}
