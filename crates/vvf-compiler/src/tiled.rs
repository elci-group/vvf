// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Brick compilation for version 12 tiled files (VVF-TD-003 Phase 3).
//!
//! A brick is compiled by `compile_scene`, the native per-pixel expert, with
//! the caller's planner and container options. Its scene-wide stages (motion,
//! modulation, curve fitting, gain) run tile-locally (VVF-TD-003 Phase 5) and,
//! as in a whole-frame encode, are kept only when they make the brick smaller,
//! so they never grow it. Each brick is verified against its samples while
//! they are resident (VVF-TD-003 §11, brick level).
use crate::{compile_scene, SceneCompileOptions};
use vvf_container::tiled::TiledWriter;
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::tiled::{BrickSource, TilePlan, TileRect};
use vvf_core::{Error, Limits, Rgb, Scene, Video};
use vvf_decoder::Decoder;

/// The samples of `rect` over `frames` (whole frames of `width` pixels).
pub fn tile_video(
    frames: &[Vec<Rgb>],
    width: u32,
    rect: TileRect,
    timebase_num: u32,
    timebase_den: u32,
    limits: &Limits,
) -> Result<Video, Error> {
    let bytes = rect
        .pixels()
        .checked_mul(frames.len())
        .and_then(|samples| samples.checked_mul(std::mem::size_of::<Rgb>()))
        .ok_or(Error::Limit("brick samples"))?;
    if bytes > limits.max_output_bytes {
        return Err(Error::Limit("brick samples"));
    }
    let mut tiles = Vec::new();
    tiles
        .try_reserve_exact(frames.len())
        .map_err(|_| Error::Limit("brick samples"))?;
    for frame in frames {
        let mut tile = Vec::new();
        tile.try_reserve_exact(rect.pixels())
            .map_err(|_| Error::Limit("brick samples"))?;
        for row in rect.y..rect.y + rect.height {
            let at = row as usize * width as usize + rect.x as usize;
            let samples = frame
                .get(at..at + rect.width as usize)
                .ok_or(Error::Invalid("brick source frame"))?;
            tile.extend_from_slice(samples);
        }
        tiles.push(tile);
    }
    Ok(Video {
        width: rect.width,
        height: rect.height,
        timebase_num,
        timebase_den,
        frames: tiles,
    })
}

/// `options` restricted to the native per-pixel expert: every scene-wide
/// stage off. Bricks compiled with these are the Phase 3 bricks, and the
/// ablation baseline for each stage.
pub fn native_options(options: &SceneCompileOptions) -> SceneCompileOptions {
    SceneCompileOptions {
        motion_cache: false,
        max_break_diff_depth: 0,
        curve_fitting: false,
        gain_curves: false,
        ..options.clone()
    }
}

fn encode_options(options: &SceneCompileOptions) -> EncodeOptions {
    EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        dcss: options.dcss,
        null_classing: options.null_classing,
    }
}

/// The smallest exact file of `scene`: its native encoding, or a version 13
/// entropy-coded one (VVF-TD-004), whichever is smaller (ties keep native).
/// A lossless compile reconstructs `video` exactly, so its samples are used
/// as they are; a lossy one is decoded for them.
fn smallest_encoding(
    scene: &Scene,
    video: &Video,
    options: &SceneCompileOptions,
    entropy_coding: bool,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let native = encode_scene(scene, &encode_options(options), limits)?;
    if !entropy_coding {
        return Ok(native);
    }
    let remaining = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(native.capacity()),
        ..*limits
    };
    let exact = (options.pixels.max_error == 0).then_some(video);
    match crate::coded::encode_coded(scene, exact, &remaining) {
        Ok(coded) if coded.len() < native.len() => Ok(coded),
        Ok(_) | Err(Error::Limit(_)) => Ok(native),
        Err(error) => Err(error),
    }
}

/// Which alternatives a brick compile evaluates (VVF-TD-003 §9, Pass 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrickSearch {
    /// `compile_scene`'s single greedy stage order.
    Greedy,
    /// Also the motion-free alternative when the greedy scene adopts motion.
    /// Motion is tried first and, once adopted, excludes modulation, so a
    /// brick whose modulation would save more keeps the smaller encoding.
    MotionOrModulation,
}

/// Compiles one brick and encodes it as a native scene file, evaluating the
/// Pass 3 alternatives: the smaller of the greedy scene and, when that scene
/// adopted motion and modulation is enabled, the motion-free scene. Ties keep
/// the greedy scene. The second compile runs under what the first encoding
/// leaves of `limits.max_output_bytes`, and falls back to the first on
/// `Error::Limit`, so the result is deterministic under the same limits.
pub fn compile_brick(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    compile_brick_searching(video, options, limits, BrickSearch::MotionOrModulation)
}

/// `compile_brick` with an explicit search, for ablation.
pub fn compile_brick_searching(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    search: BrickSearch,
) -> Result<Vec<u8>, Error> {
    compile_brick_with(video, options, limits, search, true)
}

/// `compile_brick` with an explicit search and with or without the version
/// 13 entropy-coded candidates (VVF-TD-004), for ablation.
pub fn compile_brick_with(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    search: BrickSearch,
    entropy_coding: bool,
) -> Result<Vec<u8>, Error> {
    let scene = compile_scene(video, options, limits)?;
    let adopted_motion = !scene.motion.is_empty();
    let greedy = smallest_encoding(&scene, video, options, entropy_coding, limits)?;
    drop(scene);
    if search == BrickSearch::Greedy || !adopted_motion || options.max_break_diff_depth == 0 {
        return Ok(greedy);
    }
    let motion_free = SceneCompileOptions {
        motion_cache: false,
        ..options.clone()
    };
    let remaining = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(greedy.capacity()),
        ..*limits
    };
    let alternative = compile_scene(video, &motion_free, &remaining).and_then(|scene| {
        smallest_encoding(&scene, video, &motion_free, entropy_coding, &remaining)
    });
    match alternative {
        Ok(bytes) if bytes.len() < greedy.len() => Ok(bytes),
        Ok(_) | Err(Error::Limit(_)) => Ok(greedy),
        Err(error) => Err(error),
    }
}

/// Decodes `bytes` and checks every sample against `video` within
/// `max_error`, returning the largest channel error.
pub fn verify_brick(
    bytes: &[u8],
    video: &Video,
    max_error: u8,
    limits: &Limits,
) -> Result<u8, Error> {
    let count = u32::try_from(video.frames.len()).map_err(|_| Error::Limit("frames"))?;
    let scene = parse_scene(bytes, limits)?;
    let field = &scene.field;
    if (field.width, field.height, field.frame_count) != (video.width, video.height, count)
        || (field.timebase_num, field.timebase_den) != (video.timebase_num, video.timebase_den)
    {
        return Err(Error::Invalid("brick reconstruction context"));
    }
    let decoder = Decoder::new_scene(scene, *limits)?;
    let decoded = decoder.decode_sequence(0, count)?;
    let mut worst = 0u8;
    for (source, reconstructed) in video.frames.iter().zip(&decoded.frames) {
        if source.len() != reconstructed.len() {
            return Err(Error::Invalid("brick reconstruction geometry"));
        }
        for (a, b) in source.iter().zip(reconstructed) {
            for channel in 0..3 {
                worst = worst.max(a[channel].abs_diff(b[channel]));
            }
        }
    }
    if worst > max_error {
        return Err(Error::Invalid("brick error bound violated"));
    }
    Ok(worst)
}

/// Reconstructs tile `tile`'s full timeline from a brick source, loading its
/// bricks window by window (VVF-TD-003 Phase 4: the spill store read back
/// tile-major). Only that tile's samples and one brick are resident.
pub fn tile_timeline<S: BrickSource>(
    source: &mut S,
    tile: usize,
    limits: &Limits,
) -> Result<Video, Error> {
    let plan = source.plan();
    if tile >= plan.tile_count() {
        return Err(Error::Invalid("tile index"));
    }
    let rect = plan.tile(tile);
    let bytes = rect
        .pixels()
        .checked_mul(plan.frame_count as usize)
        .and_then(|samples| samples.checked_mul(std::mem::size_of::<Rgb>()))
        .ok_or(Error::Limit("tile timeline"))?;
    if bytes > limits.max_output_bytes {
        return Err(Error::Limit("tile timeline"));
    }
    // Bricks load and decode under what the timeline leaves.
    let brick_limits = Limits {
        max_output_bytes: limits.max_output_bytes - bytes,
        ..*limits
    };
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(plan.frame_count as usize)
        .map_err(|_| Error::Limit("tile timeline"))?;
    for window in 0..plan.window_count() {
        let (start, end) = plan.window(window);
        let brick = window as usize * plan.tile_count() + tile;
        let scene = source.load_brick(brick, &brick_limits)?;
        let decoded = Decoder::new_scene(scene, brick_limits)?.decode_sequence(0, end - start)?;
        frames.extend(decoded.frames);
    }
    let (timebase_num, timebase_den) = source.timebase();
    Ok(Video {
        width: rect.width,
        height: rect.height,
        timebase_num,
        timebase_den,
        frames,
    })
}

/// Encodes a resident video as a tiled file under `plan`: every brick is
/// compiled, verified and appended in brick order. A reference and test
/// path; the command line streams frames instead of holding the video.
pub fn encode_tiled(
    video: &Video,
    plan: &TilePlan,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    video.validate(limits)?;
    if (video.width, video.height, video.frames.len())
        != (plan.width, plan.height, plan.frame_count as usize)
    {
        return Err(Error::Invalid("tile plan and source differ"));
    }
    let mut writer = TiledWriter::new(
        Vec::new(),
        *plan,
        video.timebase_num,
        video.timebase_den,
        limits,
    )?;
    while let Some((tile, window)) = writer.next_brick() {
        let (start, end) = plan.window(window);
        let samples = tile_video(
            &video.frames[start as usize..end as usize],
            video.width,
            plan.tile(tile),
            video.timebase_num,
            video.timebase_den,
            limits,
        )?;
        let brick = compile_brick(&samples, options, limits)?;
        verify_brick(&brick, &samples, options.pixels.max_error, limits)?;
        writer.append_brick(&brick)?;
    }
    writer.finish()
}
