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
use crate::{compile_scene, compile_scene_alternatives, SceneCompileOptions};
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
        regions: false,
        regional_gain: false,
        ..options.clone()
    }
}

fn encode_options(options: &SceneCompileOptions) -> EncodeOptions {
    EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    }
}

/// Programme-path length and, when samples ran, the samples-file length.
struct PathLens {
    programme: usize,
    samples: Option<usize>,
    samples_time: std::time::Duration,
}

/// What one ranked brick compile measured, for the per-brick ranking log
/// (`vvf encode --tiled --rank-log`). Reported only: nothing here
/// influences a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrickPaths {
    /// The programme path's length (the smaller of native and the coded
    /// programme over every search), when the planner ran.
    pub programme_len: Option<usize>,
    /// The samples candidate's length, when it was coded in full. `None`
    /// also when the footprint quota cancelled it.
    pub samples_len: Option<usize>,
    /// Time spent coding samples candidates, over every search.
    pub samples_time: std::time::Duration,
    /// The motion-free alternative search ran too.
    pub motion_alternative: bool,
}

/// The smallest exact file of `scene`: its native encoding, or a version 13
/// entropy-coded one (VVF-TD-004), whichever is smaller (ties keep native).
/// A lossless compile reconstructs `video` exactly, so its samples are used
/// as they are; a lossy one is decoded for them.
///
/// `field_only`, when given, is the field-only scene `scene`'s stages were
/// derived from (it decodes to the same samples). The stages are adopted by
/// native size, and version 13 codes only field-only programmes, so that
/// scene's programme is also tried (coded-size stage selection).
///
/// `skip_samples` is the programme-only ranking path. The returned length is
/// still the programme path (native, or a smaller programme), so a later
/// window can be compared with the samples file from a window that ran both.
///
/// `outside` is the length of a file the caller keeps unless this one is
/// strictly shorter; with the native length it caps the footprint quota
/// ([`crate::coded::set_footprint_quota`]).
#[allow(clippy::too_many_arguments)]
fn smallest_encoding(
    scene: &Scene,
    field_only: Option<&Scene>,
    video: &Video,
    options: &SceneCompileOptions,
    entropy_coding: bool,
    limits: &Limits,
    skip_samples: bool,
    outside: Option<usize>,
) -> Result<(Vec<u8>, PathLens), Error> {
    let mut search =
        vvf_core::expenditure::begin(vvf_core::expenditure::Operation::CandidateSearch, None);
    let native = vvf_core::expenditure::measure(
        vvf_core::expenditure::Operation::NativeCandidate,
        None,
        || encode_scene(scene, &encode_options(options), limits),
    )?;
    let native_len = native.len();
    if !entropy_coding {
        search.complete(true, Some(native_len as u64), Some(0));
        return Ok((
            native,
            PathLens {
                programme: native_len,
                samples: None,
                samples_time: std::time::Duration::ZERO,
            },
        ));
    }
    let remaining = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(native.capacity()),
        ..*limits
    };
    let exact = (options.pixels.max_error == 0).then_some(video);
    // Bricks skip candidates that their length shows cannot pay
    // (VVF-MCRFLD-001 P1, `Exclusion::Geometry`).
    let exclusion = crate::coded::Exclusion::Geometry;
    let outside = Some(outside.map_or(native_len, |outside| outside.min(native_len)));
    let coded = match field_only {
        Some(alternative) => crate::coded::encode_coded_parts(
            &[scene, alternative],
            exact,
            &remaining,
            exclusion,
            skip_samples,
            outside,
        ),
        None => crate::coded::encode_coded_parts(
            &[scene],
            exact,
            &remaining,
            exclusion,
            skip_samples,
            outside,
        ),
    };
    let programme_of = |programme_len: Option<usize>| match programme_len {
        Some(len) if len < native_len => len,
        _ => native_len,
    };
    let result = match coded {
        Ok(parts) => {
            let lens = PathLens {
                programme: programme_of(parts.programme_len),
                samples: parts.samples_len,
                samples_time: parts.samples_time,
            };
            if parts.bytes.len() < native_len {
                Ok((parts.bytes, lens))
            } else {
                Ok((native, lens))
            }
        }
        Err(Error::Limit(_)) => Ok((
            native,
            PathLens {
                programme: native_len,
                samples: None,
                samples_time: std::time::Duration::ZERO,
            },
        )),
        Err(error) => Err(error),
    };
    let bytes = result.as_ref().ok().map(|(bytes, _)| bytes.len() as u64);
    search.complete(
        result.is_ok(),
        bytes,
        bytes.map(|bytes| (native_len as u64).saturating_sub(bytes)),
    );
    result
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
    compile_brick_ranked(
        video,
        options,
        limits,
        search,
        entropy_coding,
        crate::coded::RankPath::Both,
    )
    .map(|(bytes, _)| bytes)
}

/// `compile_brick_with` on one ranking path (VVF-MADP-001 P1).
///
/// `RankPath::Samples` codes `video` and does not plan. That is the samples
/// candidate when `video` is the reconstruction, which a lossless compile's
/// source is. `Programme` plans and codes the programme path and skips
/// samples. `Both` is `compile_brick_with`, and returns the winner and
/// whether its margin was strictly over 2% when both lengths were measured.
/// The margin compares the programme path (the smaller of native and the
/// coded programme) with the samples file. Ties keep the programme path.
pub fn compile_brick_ranked(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    search: BrickSearch,
    entropy_coding: bool,
    path: crate::coded::RankPath,
) -> Result<(Vec<u8>, Option<crate::coded::WinnerMeasurement>), Error> {
    compile_brick_ranked_paths(video, options, limits, search, entropy_coding, path)
        .map(|(bytes, measured, _)| (bytes, measured))
}

/// `compile_brick_ranked`, also returning what each path measured
/// ([`BrickPaths`]) for the ranking log. The brick and the measurement are
/// the same as `compile_brick_ranked`'s.
pub fn compile_brick_ranked_paths(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    search: BrickSearch,
    entropy_coding: bool,
    path: crate::coded::RankPath,
) -> Result<(Vec<u8>, Option<crate::coded::WinnerMeasurement>, BrickPaths), Error> {
    let path = crate::coded::effective_path(path, entropy_coding, options.pixels.max_error == 0);
    if path == crate::coded::RankPath::Samples {
        let started = std::time::Instant::now();
        let bytes = crate::coded::encode_ranked_samples(video, limits)?;
        let paths = BrickPaths {
            programme_len: None,
            samples_len: Some(bytes.len()),
            samples_time: started.elapsed(),
            motion_alternative: false,
        };
        return Ok((bytes, None, paths));
    }
    let skip_samples = path == crate::coded::RankPath::Programme;
    let (greedy, greedy_lens) =
        compile_one(video, options, limits, entropy_coding, skip_samples, None)?;
    let try_motion = search == BrickSearch::MotionOrModulation
        && greedy_lens.adopted_motion
        && options.max_break_diff_depth > 0;
    if !try_motion {
        let paths = brick_paths(&greedy_lens.paths, None);
        return Ok((greedy, measure(&greedy_lens.paths, None), paths));
    }
    let motion_free = SceneCompileOptions {
        motion_cache: false,
        ..options.clone()
    };
    let remaining = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(greedy.capacity()),
        ..*limits
    };
    // The alternative replaces the greedy brick only when strictly shorter,
    // so the greedy brick is complete and caps its footprint quota.
    let alternative = compile_one(
        video,
        &motion_free,
        &remaining,
        entropy_coding,
        skip_samples,
        Some(greedy.len()),
    );
    match alternative {
        Ok((bytes, lens)) if bytes.len() < greedy.len() => Ok((
            bytes,
            measure(&greedy_lens.paths, Some(&lens.paths)),
            brick_paths(&greedy_lens.paths, Some(&lens.paths)),
        )),
        Ok((_, lens)) => Ok((
            greedy,
            measure(&greedy_lens.paths, Some(&lens.paths)),
            brick_paths(&greedy_lens.paths, Some(&lens.paths)),
        )),
        Err(Error::Limit(_)) => Ok((
            greedy,
            measure(&greedy_lens.paths, None),
            brick_paths(&greedy_lens.paths, None),
        )),
        Err(error) => Err(error),
    }
}

/// The [`BrickPaths`] of one or two searches, combined as [`measure`]
/// combines them: the shorter programme, the first search's samples file.
fn brick_paths(first: &PathLens, second: Option<&PathLens>) -> BrickPaths {
    let mut programme = first.programme;
    let mut samples = first.samples;
    let mut samples_time = first.samples_time;
    if let Some(second) = second {
        programme = programme.min(second.programme);
        if samples.is_none() {
            samples = second.samples;
        }
        samples_time += second.samples_time;
    }
    BrickPaths {
        programme_len: Some(programme),
        samples_len: samples,
        samples_time,
        motion_alternative: second.is_some(),
    }
}

struct SearchLens {
    paths: PathLens,
    /// The greedy scene adopted motion, so the motion-free alternative is tried.
    adopted_motion: bool,
}

fn compile_one(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    entropy_coding: bool,
    skip_samples: bool,
    outside: Option<usize>,
) -> Result<(Vec<u8>, SearchLens), Error> {
    let (scene, field_only) = compile_alternatives(video, options, entropy_coding, limits)?;
    let adopted_motion = !scene.motion.is_empty();
    let (bytes, paths) = smallest_encoding(
        &scene,
        field_only.as_ref(),
        video,
        options,
        entropy_coding,
        limits,
        skip_samples,
        outside,
    )?;
    Ok((
        bytes,
        SearchLens {
            paths,
            adopted_motion,
        },
    ))
}

/// Winner of the programme path against samples. The programme path across
/// two searches is the smaller of the two; samples are the first search's
/// file, which was coded under the wider limit.
fn measure(first: &PathLens, second: Option<&PathLens>) -> Option<crate::coded::WinnerMeasurement> {
    let mut programme = first.programme;
    let mut samples = first.samples;
    if let Some(second) = second {
        programme = programme.min(second.programme);
        if samples.is_none() {
            samples = second.samples;
        }
    }
    let samples = samples?;
    let (winner, shorter, longer) = if samples < programme {
        (crate::coded::RankedWinner::Samples, samples, programme)
    } else {
        (crate::coded::RankedWinner::Programme, programme, samples)
    };
    Some(crate::coded::WinnerMeasurement {
        winner,
        margin_exceeds: crate::coded::margin_exceeds_two_percent(shorter, longer),
    })
}

/// The compiled scene and, with entropy coding, the field-only scene its
/// stages were derived from (`compile_scene_alternatives`, which charges the
/// retained scene against `limits`). Without entropy coding this is
/// `compile_scene`, so native-only bricks are unchanged.
fn compile_alternatives(
    video: &Video,
    options: &SceneCompileOptions,
    entropy_coding: bool,
    limits: &Limits,
) -> Result<(Scene, Option<Scene>), Error> {
    vvf_core::expenditure::measure(vvf_core::expenditure::Operation::Plan, None, || {
        if !entropy_coding {
            return Ok((compile_scene(video, options, limits)?, None));
        }
        let alternatives = compile_scene_alternatives(video, options, limits)?;
        Ok((alternatives.primary, alternatives.field_only))
    })
}

/// Decodes `bytes` and checks every sample against `video` within
/// `max_error`, returning the largest channel error.
pub fn verify_brick(
    bytes: &[u8],
    video: &Video,
    max_error: u8,
    limits: &Limits,
) -> Result<u8, Error> {
    vvf_core::expenditure::measure(
        vvf_core::expenditure::Operation::Verify,
        Some(bytes.len() as u64),
        || {
            let count = u32::try_from(video.frames.len()).map_err(|_| Error::Limit("frames"))?;
            let scene = parse_scene(bytes, limits)?;
            let field = &scene.field;
            if (field.width, field.height, field.frame_count) != (video.width, video.height, count)
                || (field.timebase_num, field.timebase_den)
                    != (video.timebase_num, video.timebase_den)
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
        },
    )
}

/// Reconstructs tile `tile`'s full timeline from a brick source, loading its
/// bricks window by window (VVF-TD-003 Phase 4: the spill store read back
/// tile-major). Only that tile's samples and one brick are resident.
pub fn tile_timeline<S: BrickSource>(
    source: &mut S,
    tile: usize,
    limits: &Limits,
) -> Result<Video, Error> {
    vvf_core::expenditure::measure(vvf_core::expenditure::Operation::Timeline, None, || {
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
            let decoded =
                Decoder::new_scene(scene, brick_limits)?.decode_sequence(0, end - start)?;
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
        let bound = options
            .pixels
            .max_error
            .max(vvf_container::coded::shift_error());
        verify_brick(&brick, &samples, bound, limits)?;
        writer.append_brick(&brick)?;
    }
    writer.finish()
}
