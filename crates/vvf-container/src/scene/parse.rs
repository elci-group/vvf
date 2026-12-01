// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Field scene (v2/v3/v6/v14) decoding: framing, row models or the v14
//! region table, the fixed property block, then dictionary, pixel and motion
//! tables.
use super::header::Dimensions;
use super::pixels::{self, Layout, Tally};
use super::{dictionary_read, header, motion, ContainerStats};
use crate::{add, dcss, mul, subspace, Budget, Reader, HEADER_BYTES};
use vvf_core::{ChromaticLine, ChromaticRegion, ColourSpace, Error, Limits, Programme, Rgb, Scene};

pub(super) fn parse_field_scene(
    bytes: &[u8],
    limits: &Limits,
) -> Result<(Scene, ContainerStats), Error> {
    let (mut reader, version) = header::open(bytes, limits, 44, "truncated scene header", |v| {
        v == 2 || v == 3 || v == 6 || v == 14
    })?;
    let dims = header::read_dimensions(&mut reader, limits)?;
    let pixel_count = dims.pixel_count as usize;
    let mut budget = Budget {
        limits,
        bytes: 0,
        work: bytes.len(),
    };
    let model_start = reader.position;
    let (models, regions) = read_models(&mut reader, &mut budget, version, &dims)?;
    let model_bytes = reader.position - model_start;
    let (space, null_rgb, property_bytes) = read_properties(&mut reader, &mut budget, version)?;
    let (dictionary, knots_total) =
        dictionary_read::read_dictionary(&mut reader, &mut budget, limits, dims.frame_count)?;
    let dict_count = dictionary.len();
    let dict_end = reader.position;
    let layout = Layout {
        limits,
        version,
        width: dims.width,
        frame_count: dims.frame_count,
        pixel_count,
        models: &models,
        regions: regions.as_slice(),
        space,
        null_rgb,
        dictionary: &dictionary,
    };
    let mut tally = Tally {
        knots: knots_total,
        ..Tally::default()
    };
    let pixels = pixels::read_pixels(&mut reader, &mut budget, &layout, &mut tally)?;
    let motion_start = reader.position;
    let (motion, motion_work) = motion::read(&mut reader, &mut budget, limits, dims.frame_count)?;
    let cache_count = motion.len();
    if reader.remaining() != 0 {
        return Err(Error::Invalid("trailing scene bytes"));
    }
    // Validate expanded resources and their unique identity before publication.
    budget.work(add(
        add(pixel_count, tally.gates)?,
        add(
            add(tally.knots, tally.raw)?,
            add(motion_work, mul(cache_count, cache_count)?)?,
        )?,
    )?)?;
    let scene = Scene {
        field: Programme {
            width: dims.width,
            height: dims.height,
            timebase_num: dims.timebase_num,
            timebase_den: dims.timebase_den,
            frame_count: dims.frame_count,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion,
    };
    scene.validate(limits)?;
    let stats = ContainerStats {
        wire_version: version,
        dictionary_entries: dict_count,
        dictionary_bytes: dict_end - HEADER_BYTES - model_bytes - property_bytes,
        dictionary_references: tally.references,
        motion_caches: cache_count,
        motion_bytes: reader.position - motion_start,
        subspace_rows: models.iter().filter(|m| m.is_some()).count(),
        subspace_regions: regions.len(),
        subspace_bytes: model_bytes,
        modulation_curves: 0,
        modulation_bytes: 0,
        gain_knots: 0,
        gain_bytes: 0,
        regional_groups: 0,
        regional_bytes: 0,
        dcss_bytes: property_bytes,
        null_references: tally.omitted,
        zones: 0,
        zone_bytes: 0,
    };
    Ok((scene, stats))
}

/// Versions 3 and 6 carry one SS-1 row descriptor per row; version 14 carries
/// the rectangular region table instead and no row descriptors at all.
fn read_models(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    version: u16,
    dims: &Dimensions,
) -> Result<(Vec<Option<ChromaticLine>>, Vec<ChromaticRegion>), Error> {
    let mut models = Vec::new();
    let mut regions = Vec::new();
    match version {
        3 | 6 => {
            let rows = dims.height as usize;
            if rows > reader.remaining() {
                return Err(Error::Invalid("chromatic row table"));
            }
            budget.work(rows)?;
            models = budget.allocate(rows)?;
            for _ in 0..rows {
                models.push(subspace::read_model(reader)?);
            }
        }
        14 => {
            regions = subspace::read_regions(reader, budget, dims.width, dims.height)?;
        }
        _ => {}
    }
    Ok((models, regions))
}

/// Versions 6 and 14 carry a fixed nine-byte scene property block. Returns
/// the contracted colour space, the null reference and the block's size.
fn read_properties(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    version: u16,
) -> Result<(Option<ColourSpace>, Rgb, usize), Error> {
    let mut space: Option<ColourSpace> = None;
    let mut null_rgb: Rgb = [0; 3];
    let mut property_bytes = 0;
    if version == 6 || version == 14 {
        if reader.remaining() < 9 {
            return Err(Error::Invalid("scene property block"));
        }
        budget.work(9)?;
        let (parsed_space, parsed_null) = dcss::read_block(reader)?;
        space = Some(parsed_space);
        null_rgb = parsed_null;
        property_bytes = 9;
    }
    Ok((space, null_rgb, property_bytes))
}
