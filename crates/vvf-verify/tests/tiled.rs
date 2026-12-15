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
    let limits = Limits::default();
    let video = procedural(37, 29, 23);
    let plan = TilePlan::new(37, 29, 23, 16, 16, 10, &limits).unwrap();
    let file = mixed_bricks(&video, plan, &limits);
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

/// A tiled file whose bricks cycle through version 13 samples, keyed
/// samples, a version 13 programme and the smallest compiled brick.
fn mixed_bricks(video: &Video, plan: TilePlan, limits: &Limits) -> Vec<u8> {
    use vvf_container::coded::{encode_programme, encode_samples_with, KeyPolicy};
    let limits = *limits;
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
    writer.finish().unwrap()
}

/// Parallel brick decoding (the decoder's VVF-PAR-001): at every worker
/// count the frames are the serial decoder's, over streamed and loaded
/// bricks and ranges inside, across and at the edges of windows; a source
/// that cannot fetch, or a budget that admits one brick, decodes serially;
/// and a damaged brick gives the serial decoder's error.
#[test]
fn parallel_bricks_decode_as_serial_at_every_worker_count() {
    let limits = Limits::default();
    let video = procedural(37, 29, 23);
    let plan = TilePlan::new(37, 29, 23, 16, 16, 10, &limits).unwrap();
    let file = mixed_bricks(&video, plan, &limits);
    let open = |limits: Limits, workers: usize| {
        TiledDecoder::new(
            TiledFile::open(Cursor::new(&file[..]), &limits).unwrap(),
            limits,
        )
        .unwrap()
        .with_workers(workers)
    };
    let ranges = [
        (0, 23),
        (0, 1),
        (4, 9),
        (9, 11),
        (10, 20),
        (22, 23),
        (7, 21),
    ];
    for workers in [1, 2, 3, 4, 8] {
        let mut decoder = open(limits, workers);
        for (start, end) in ranges {
            let part = decoder.decode_sequence(start, end).unwrap();
            assert_eq!(
                part.frames,
                video.frames[start as usize..end as usize],
                "{workers} workers, {start}..{end}"
            );
        }
        assert_eq!(decoder.serial_fallbacks(), 0, "{workers} workers");
        let mut loaded = TiledDecoder::new(
            Loaded(TiledFile::open(Cursor::new(&file[..]), &limits).unwrap()),
            limits,
        )
        .unwrap()
        .with_workers(workers);
        assert_eq!(loaded.decode_sequence(0, 23).unwrap().frames, video.frames);
    }
    // Tight budgets: from too little for any brick, through one brick at a
    // time, to a few at once. The outcome is the serial decoder's.
    let output = 37 * 29 * 23 * 3;
    let mut succeeded = 0;
    for headroom in [20_000, 60_000, 100_000, 150_000, 250_000, 400_000] {
        let tight = Limits {
            max_output_bytes: output + headroom,
            ..limits
        };
        let serial = open(tight, 1)
            .decode_sequence(0, 23)
            .map(|video| video.frames);
        for workers in [2, 8] {
            let parallel = open(tight, workers)
                .decode_sequence(0, 23)
                .map(|video| video.frames);
            assert_eq!(parallel, serial, "headroom {headroom}, {workers} workers");
        }
        succeeded += usize::from(serial.is_ok());
    }
    assert!(succeeded >= 2, "budgets too tight to test");

    // Damage one byte in each of several bricks, in turn: the error (or
    // success, when the damage is benign) is the serial decoder's.
    let source = TiledFile::open(Cursor::new(&file[..]), &limits).unwrap();
    let index = source.index().clone();
    let mut at = 40u64; // the tiled header
    for brick in 0..plan.brick_count() {
        let length = index.brick_bytes(brick);
        if brick % 3 == 1 {
            let mut damaged = file.clone();
            let byte = (at + length / 2) as usize;
            damaged[byte] ^= 0x5a;
            let decode = |workers: usize| {
                let mut decoder = TiledDecoder::new(
                    TiledFile::open(Cursor::new(&damaged[..]), &limits).unwrap(),
                    limits,
                )
                .unwrap()
                .with_workers(workers);
                let result = decoder.decode_sequence(0, 23).map(|video| video.frames);
                (result, decoder.serial_fallbacks())
            };
            let (serial, _) = decode(1);
            assert!(serial.is_err(), "brick {brick}: damage was benign");
            for workers in [2, 4, 8] {
                // The parallel attempt ran, failed and was redone serially.
                assert_eq!(
                    decode(workers),
                    (serial.clone(), 1),
                    "brick {brick}, {workers} workers"
                );
            }
        }
        at += length;
    }
}

/// VVF-PDR prototype: progressive publication gives the serial decoder's
/// frames, in tick order, at every worker count, lookahead and number of
/// windows in flight, for any range; a source that cannot fetch bricks is
/// refused.
#[test]
fn progressive_decode_publishes_the_serial_frames_in_order() {
    let limits = Limits::default();
    let video = procedural(37, 29, 23);
    let plan = TilePlan::new(37, 29, 23, 16, 16, 10, &limits).unwrap();
    let file = mixed_bricks(&video, plan, &limits);
    let ranges = [
        (0, 23),
        (0, 1),
        (4, 9),
        (9, 11),
        (10, 20),
        (22, 23),
        (7, 21),
    ];
    let spill = std::env::temp_dir();
    for (workers, spill) in [
        (1, None),
        (2, None),
        (3, Some(&spill)),
        (8, None),
        (8, Some(&spill)),
    ] {
        for (lookahead, ahead) in [(1, 1), (2, 1), (5, 1), (1, 2), (2, 3), (3, 9)] {
            let mut decoder = TiledDecoder::new(
                TiledFile::open(Cursor::new(&file[..]), &limits).unwrap(),
                limits,
            )
            .unwrap()
            .with_workers(workers)
            .with_progressive_spill(spill.cloned());
            for (start, end) in ranges {
                let mut ticks = Vec::new();
                let mut frames = Vec::new();
                decoder
                    .decode_progressive(start, end, lookahead, ahead, &mut |tick, frame| {
                        ticks.push(tick);
                        frames.push(frame.to_vec());
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(ticks, (start..end).collect::<Vec<_>>());
                assert_eq!(
                    frames,
                    video.frames[start as usize..end as usize],
                    "{workers} workers, spill {spill:?}, lookahead {lookahead}, ahead {ahead}, {start}..{end}"
                );
            }
        }
    }
    let mut loaded = TiledDecoder::new(
        Loaded(TiledFile::open(Cursor::new(&file[..]), &limits).unwrap()),
        limits,
    )
    .unwrap();
    assert!(loaded
        .decode_progressive(0, 23, 2, 2, &mut |_, _| Ok(()))
        .is_err());
}

/// VVF-DME-001 D2: under any envelope, from none to ample, the progressive
/// decoder publishes the serial frames; windows beyond the one due are
/// admitted only when they fit, and every lease is released at the end.
#[test]
fn progressive_decode_under_a_memory_envelope_is_exact_and_releases_its_leases() {
    use vvf_decoder::tiled::Envelope;
    let limits = Limits::default();
    let video = procedural(37, 29, 23);
    let plan = TilePlan::new(37, 29, 23, 16, 16, 10, &limits).unwrap();
    let file = mixed_bricks(&video, plan, &limits);
    // Its own directory: spill files are named by process and brick, and
    // the other progressive test spills at the same time.
    let spill = std::env::temp_dir().join(format!("vvf-dme-test-{}", std::process::id()));
    std::fs::create_dir_all(&spill).unwrap();
    for target in [0u64, 40_000, 1 << 30] {
        for (workers, spill) in [(1, None), (4, None), (8, Some(&spill))] {
            for (lookahead, ahead) in [(1, 1), (2, 3), (3, 9)] {
                let envelope = Envelope::new(target);
                let mut decoder = TiledDecoder::new(
                    TiledFile::open(Cursor::new(&file[..]), &limits).unwrap(),
                    limits,
                )
                .unwrap()
                .with_workers(workers)
                .with_progressive_spill(spill.cloned())
                .with_envelope(Some(envelope.clone()));
                for (start, end) in [(0, 23), (4, 9), (7, 21)] {
                    let mut frames = Vec::new();
                    decoder
                        .decode_progressive(start, end, lookahead, ahead, &mut |_, frame| {
                            frames.push(frame.to_vec());
                            Ok(())
                        })
                        .unwrap();
                    assert_eq!(
                        frames,
                        video.frames[start as usize..end as usize],
                        "target {target}, {workers} workers, lookahead {lookahead}, ahead {ahead}"
                    );
                    assert_eq!(envelope.outstanding(), 0, "every lease released");
                }
                let report = envelope.report();
                assert!(report.mandatory > 0 && report.peak_total > 0, "{report}");
                if target == 0 {
                    assert_eq!(report.optional_admitted, 0, "{report}");
                    assert!(report.mandatory_over > 0, "{report}");
                }
                if target == 1 << 30 && ahead > 1 {
                    assert!(report.optional_admitted > 0, "{report}");
                    assert_eq!(report.mandatory_over, 0, "{report}");
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&spill);
}
