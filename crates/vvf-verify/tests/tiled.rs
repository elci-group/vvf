// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 12 tiled files: exact round trips and the whole-frame oracle.
use std::io::Cursor;
use vvf_compiler::coded::{encode_coded, encode_coded_over};
use vvf_compiler::tiled::{
    compile_brick, compile_brick_searching, encode_tiled, native_options, tile_timeline,
    tile_video, verify_brick, BrickSearch,
};
use vvf_compiler::{compile_scene, compile_scene_alternatives, SceneCompileOptions};
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::tiled::TilePlan;
use vvf_core::{Limits, Rgb, Scene, Video};
use vvf_decoder::tiled::TiledDecoder;
use vvf_verify::{quality, synthetic};

const GENERATORS: [&str; 13] = [
    "static",
    "gradient",
    "flash",
    "cut",
    "noise",
    "repeat",
    "moving",
    "overlap",
    "illumination",
    "exceptions",
    "correlated",
    "exposure",
    "colour-gain",
];

/// The file a lossless brick holds: the native encoding of its scene or the
/// version 13 entropy-coded one (VVF-TD-004), whichever is smaller.
fn smallest(scene: &Scene, video: &Video, encoding: &EncodeOptions, limits: &Limits) -> Vec<u8> {
    let native = encode_scene(scene, encoding, limits).unwrap();
    let coded = encode_coded(scene, Some(video), limits).unwrap();
    if coded.len() < native.len() {
        coded
    } else {
        native
    }
}

/// A brick's expected encoding (VVF-TD-004, coded-size stage selection):
/// the smallest of the primary scene's native file and the version 13 files
/// of the primary and of the field-only scene its stages were derived from.
fn smallest_over(
    video: &Video,
    options: &SceneCompileOptions,
    encoding: &EncodeOptions,
    limits: &Limits,
) -> Vec<u8> {
    let alternatives = compile_scene_alternatives(video, options, limits).unwrap();
    let native = encode_scene(&alternatives.primary, encoding, limits).unwrap();
    let mut scenes = vec![&alternatives.primary];
    scenes.extend(alternatives.field_only.as_ref());
    let coded = encode_coded_over(&scenes, Some(video), limits).unwrap();
    if coded.len() < native.len() {
        coded
    } else {
        native
    }
}

fn decode_all(file: &[u8], limits: Limits) -> Video {
    let source = TiledFile::open(Cursor::new(file), &limits).unwrap();
    let mut decoder = TiledDecoder::new(source, limits).unwrap();
    let count = decoder.frame_count();
    decoder.decode_sequence(0, count).unwrap()
}

/// A larger procedural clip: a drifting gradient, a static region, a moving
/// block and sparse noise, so bricks see every gate model and edge tiles.
fn procedural(width: u32, height: u32, frames: u32) -> Video {
    let mut state = 0x9e37_79b9u32;
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..frames)
            .map(|t| {
                (0..height)
                    .flat_map(|y| (0..width).map(move |x| (x, y)))
                    .map(|(x, y)| {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let block = (x + 3 * t) % width < 9 && y > height / 3 && y < height / 2;
                        let base: Rgb = if y < height / 4 {
                            [40, 90, 140]
                        } else {
                            [(x * 3 + t) as u8, (y * 2) as u8, ((x + y) / 2) as u8]
                        };
                        let rgb = if block { [250, 20, 20] } else { base };
                        if state >> 28 == 0 {
                            [(state >> 8) as u8, (state >> 16) as u8, rgb[2]]
                        } else {
                            rgb
                        }
                    })
                    .collect()
            })
            .collect(),
    }
}

#[test]
fn synthetic_sources_round_trip_exactly_under_every_plan() {
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    for name in GENERATORS {
        let video = synthetic(name).unwrap();
        let frames = video.frames.len() as u32;
        for (tile_width, tile_height, window) in [
            (16, 12, 32),
            (8, 8, 8),
            (5, 7, 3),
            (16, 1, 1),
            (1, 12, 32),
            (7, 5, 13),
        ] {
            let plan =
                TilePlan::new(16, 12, frames, tile_width, tile_height, window, &limits).unwrap();
            let file = encode_tiled(&video, &plan, &options, &limits)
                .unwrap_or_else(|error| panic!("{name} {plan:?}: {error}"));
            assert_eq!(
                decode_all(&file, limits).frames,
                video.frames,
                "{name} {plan:?}"
            );
        }
    }
}

#[test]
fn ranges_straddling_windows_and_lossy_bounds() {
    let limits = Limits::default();
    let video = procedural(70, 45, 20);
    let plan = TilePlan::new(70, 45, 20, 16, 16, 6, &limits).unwrap();
    assert_eq!((plan.tile_count(), plan.window_count()), (15, 4));
    let exact = encode_tiled(&video, &plan, &SceneCompileOptions::default(), &limits).unwrap();
    let source = TiledFile::open(Cursor::new(&exact[..]), &limits).unwrap();
    let mut decoder = TiledDecoder::new(source, limits).unwrap();
    for (start, end) in [
        (0, 20),
        (5, 7),
        (11, 13),
        (17, 20),
        (0, 1),
        (19, 20),
        (3, 15),
    ] {
        let part = decoder.decode_sequence(start, end).unwrap();
        assert_eq!(part.frames, video.frames[start as usize..end as usize]);
    }
    assert_eq!(decoder.decode_frame(12).unwrap(), video.frames[12]);
    assert!(decoder.decode_sequence(4, 4).is_err());
    assert!(decoder.decode_sequence(0, 21).is_err());
    let mut lossy_options = SceneCompileOptions::default();
    lossy_options.pixels.max_error = 3;
    let lossy = encode_tiled(&video, &plan, &lossy_options, &limits).unwrap();
    let decoded = decode_all(&lossy, limits);
    assert!(quality(&video.frames, &decoded.frames).unwrap().max_error <= 3);
    assert!(lossy.len() < exact.len());
}

#[test]
fn one_brick_equals_the_whole_frame_native_file_plus_framing() {
    let limits = Limits::default();
    let mut sources: Vec<Video> = GENERATORS
        .iter()
        .map(|name| synthetic(name).unwrap())
        .collect();
    sources.push(procedural(70, 45, 20));
    // Phase 3 bricks (native only) and Phase 5 bricks (every scene stage).
    for options in [
        native_options(&SceneCompileOptions::default()),
        SceneCompileOptions::default(),
    ] {
        let encoding = EncodeOptions {
            shared_functions: options.shared_functions,
            subspacing: options.subspacing,
            regions: options.regions,
            dcss: options.dcss,
            null_classing: options.null_classing,
        };
        for video in &sources {
            let frames = video.frames.len() as u32;
            let plan = TilePlan::new(
                video.width,
                video.height,
                frames,
                video.width,
                video.height,
                frames,
                &limits,
            )
            .unwrap();
            let tiled = encode_tiled(video, &plan, &options, &limits).unwrap();
            // The whole-frame file under the same Pass 3 search: the greedy
            // scene, or the motion-free one when that is smaller.
            let scene = compile_scene(video, &options, &limits).unwrap();
            let mut whole = smallest(&scene, video, &encoding, &limits);
            if !scene.motion.is_empty() && options.max_break_diff_depth > 0 {
                let motion_free = SceneCompileOptions {
                    motion_cache: false,
                    ..options.clone()
                };
                let alternative = smallest(
                    &compile_scene(video, &motion_free, &limits).unwrap(),
                    video,
                    &encoding,
                    &limits,
                );
                if alternative.len() < whole.len() {
                    whole = alternative;
                }
            }
            // 40-byte header, 16-byte index (one length) and 16-byte trailer.
            assert_eq!(tiled.len(), whole.len() + 72);
            assert_eq!(&tiled[40..40 + whole.len()], &whole[..]);
        }
    }
}

/// VVF-TD-003 Phase 4: a lossless short-window file read back tile by tile
/// gives each tile's exact full timeline, and compiling those timelines gives
/// exactly the file a single window over the whole clip would.
#[test]
fn spilled_timelines_are_exact_and_consolidate_to_the_full_window_file() {
    let limits = Limits::default();
    let video = procedural(70, 45, 20);
    let spill_plan = TilePlan::new(70, 45, 20, 16, 16, 3, &limits).unwrap();
    let final_plan = TilePlan::new(70, 45, 20, 16, 16, 20, &limits).unwrap();
    let lossless = SceneCompileOptions::default();
    let spill = encode_tiled(&video, &spill_plan, &lossless, &limits).unwrap();
    let mut source = TiledFile::open(Cursor::new(&spill[..]), &limits).unwrap();
    for max_error in [0, 3] {
        let mut options = SceneCompileOptions::default();
        options.pixels.max_error = max_error;
        let mut writer = TiledWriter::new(Vec::new(), final_plan, 1, 24, &limits).unwrap();
        for tile in 0..final_plan.tile_count() {
            let timeline = tile_timeline(&mut source, tile, &limits).unwrap();
            let expected =
                tile_video(&video.frames, 70, final_plan.tile(tile), 1, 24, &limits).unwrap();
            assert_eq!(timeline, expected, "tile {tile}");
            let brick = compile_brick(&timeline, &options, &limits).unwrap();
            verify_brick(&brick, &timeline, max_error, &limits).unwrap();
            writer.append_brick(&brick).unwrap();
        }
        let consolidated = writer.finish().unwrap();
        assert_eq!(
            consolidated,
            encode_tiled(&video, &final_plan, &options, &limits).unwrap()
        );
    }
    assert!(tile_timeline(&mut source, final_plan.tile_count(), &limits).is_err());
}

/// VVF-TD-003 Phase 5, Pass 3: a brick is the smaller of the greedy scene and,
/// when that scene adopted motion, the motion-free scene; ties keep greedy.
/// Each is encoded by `smallest_over`, which also tries the field-only scene
/// the stages were derived from (VVF-TD-004): never larger than encoding the
/// stage-selected scene alone, and smaller on some fixtures.
#[test]
fn brick_search_keeps_the_smaller_of_motion_and_motion_free() {
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let motion_free = SceneCompileOptions {
        motion_cache: false,
        ..options.clone()
    };
    let encoding = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let mut sources: Vec<Video> = GENERATORS
        .iter()
        .map(|name| synthetic(name).unwrap())
        .collect();
    let clip = procedural(70, 45, 20);
    let plan = TilePlan::new(70, 45, 20, 16, 16, 20, &limits).unwrap();
    for tile in 0..plan.tile_count() {
        sources.push(tile_video(&clip.frames, 70, plan.tile(tile), 1, 24, &limits).unwrap());
    }
    let (mut searched, mut shrunk) = (0, 0);
    for video in &sources {
        let scene = compile_scene(video, &options, &limits).unwrap();
        let primary_only = smallest(&scene, video, &encoding, &limits);
        let greedy = smallest_over(video, &options, &encoding, &limits);
        assert!(greedy.len() <= primary_only.len());
        shrunk += usize::from(greedy.len() < primary_only.len());
        assert_eq!(
            compile_brick_searching(video, &options, &limits, BrickSearch::Greedy).unwrap(),
            greedy
        );
        let expected = if scene.motion.is_empty() {
            greedy
        } else {
            searched += 1;
            let alternative = smallest_over(video, &motion_free, &encoding, &limits);
            if alternative.len() < greedy.len() {
                alternative
            } else {
                greedy
            }
        };
        let brick = compile_brick(video, &options, &limits).unwrap();
        assert_eq!(brick, expected);
        verify_brick(&brick, video, 0, &limits).unwrap();
    }
    assert!(searched >= 2, "only {searched} sources adopted motion");
    assert!(shrunk >= 1, "the field-only alternative never helped");
}

/// A brick source that never streams, so every brick is loaded as a scene.
struct Loaded<S>(S);

impl<S: vvf_core::tiled::BrickSource> vvf_core::tiled::BrickSource for Loaded<S> {
    fn plan(&self) -> TilePlan {
        self.0.plan()
    }

    fn timebase(&self) -> (u32, u32) {
        self.0.timebase()
    }

    fn load_brick(&mut self, brick: usize, limits: &Limits) -> Result<Scene, vvf_core::Error> {
        self.0.load_brick(brick, limits)
    }
}

/// TD-003 open decision 4: version 13 samples bricks (keyed or not), mixed
/// with programme and native bricks, decode the same whether streamed from
/// their last key or loaded as scenes, over ranges inside, across and at
/// the edges of windows.
#[test]
fn streamed_samples_bricks_equal_loaded_scenes() {
    use vvf_container::coded::{encode_programme, encode_samples_with, KeyPolicy};
    let limits = Limits::default();
    let video = procedural(37, 29, 23);
    let plan = TilePlan::new(37, 29, 23, 16, 16, 10, &limits).unwrap();
    let options = native_options(&SceneCompileOptions::default());
    let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
    let mut index = 0;
    while let Some((tile, window)) = writer.next_brick() {
        let (start, end) = plan.window(window);
        let samples = tile_video(
            &video.frames[start as usize..end as usize],
            video.width,
            plan.tile(tile),
            1,
            24,
            &limits,
        )
        .unwrap();
        let brick = match index % 4 {
            0 => vvf_container::coded::encode_samples(&samples, &limits).unwrap(),
            1 => {
                let policy = KeyPolicy {
                    cuts: false,
                    max_interval: Some(3),
                };
                encode_samples_with(&samples, policy, &limits).unwrap()
            }
            2 => {
                let scene = compile_scene(&samples, &options, &limits).unwrap();
                encode_programme(&scene, &limits).unwrap()
            }
            _ => compile_brick(&samples, &options, &limits).unwrap(),
        };
        writer.append_brick(&brick).unwrap();
        index += 1;
    }
    let file = writer.finish().unwrap();
    let mut streamed = TiledDecoder::new(
        TiledFile::open(Cursor::new(&file[..]), &limits).unwrap(),
        limits,
    )
    .unwrap();
    let mut loaded = TiledDecoder::new(
        Loaded(TiledFile::open(Cursor::new(&file[..]), &limits).unwrap()),
        limits,
    )
    .unwrap();
    for (start, end) in [
        (0, 23),
        (0, 1),
        (4, 9),
        (9, 11),
        (10, 20),
        (22, 23),
        (7, 21),
    ] {
        let a = streamed.decode_sequence(start, end).unwrap();
        let b = loaded.decode_sequence(start, end).unwrap();
        assert_eq!(a.frames, b.frames, "{start}..{end}");
        assert_eq!(a.frames, video.frames[start as usize..end as usize]);
    }
}
