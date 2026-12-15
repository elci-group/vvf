//! IR2 is experimental. These tests stay on small frames. The 1024², 2048²
//! and 4096² checks compare JSON size only.

use vvf_core::{Limits, Video};
use vvf_decoder::Decoder;
use vvf_gbr::ir2::{
    discover_frame, discover_frames, execute, execute_progressive, periodic_opcode, periodic_tile,
    Discovery, Op, PatchPixel, Programme, MAX_FRAMES,
};
use vvf_gbr::periodic::{self, candidate};
use vvf_gbr::protocol::parse_candidate;

fn paint(width: usize, height: usize, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<[u8; 3]> {
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            pixels.push(pixel(x, y));
        }
    }
    pixels
}

fn assert_err(result: Result<Vec<[u8; 3]>, vvf_gbr::Error>, needle: &str) {
    let message = result.expect_err("expected IR2 error").to_string();
    assert!(message.contains(needle), "{message}");
}

fn labels(discovery: &Discovery) -> Vec<String> {
    discovery
        .programmes
        .iter()
        .map(vvf_gbr::ir2::op_label)
        .collect()
}

#[test]
fn affine_field_is_exact() {
    let origin = [10, 20, 30];
    let step_x = [1, 0, -1];
    let step_y = [0, 2, 0];
    let programme = Programme {
        width: 16,
        height: 8,
        frames: 1,
        ops: vec![Op::AffineField {
            origin,
            step_x,
            step_y,
        }],
    };
    let got = execute(&programme).expect("affine");
    let expect = paint(16, 8, |x, y| {
        [
            (origin[0] + step_x[0] * x as i64) as u8,
            (origin[1] + step_y[1] * y as i64) as u8,
            (origin[2] + step_x[2] * x as i64) as u8,
        ]
    });
    assert_eq!(got, expect);
}

#[test]
fn periodic_opcode_and_tile_match_partial_height() {
    for (width, height) in [(64, 40), (320, 300)] {
        for programme in [periodic_opcode(width, height), periodic_tile(width, height)] {
            let got = execute(&programme).expect("periodic");
            assert_eq!(periodic::mismatch(&got, width as usize), None);
        }
    }
    let partial = periodic_tile(64, 40);
    assert_eq!(partial.ops.len(), 1);
    let off_grid = periodic_tile(320, 300);
    assert_eq!(off_grid.ops.len(), 2);
}

#[test]
fn structured_periodic_programmes_meet_the_size_target_without_execution() {
    let anchors = [
        (1024, 1536, 68_568),
        (2048, 2816, 122_313),
        (4096, 5120, 219_271),
    ];
    for (side, instructions, bytes) in anchors {
        let tile = periodic_tile(side, side);
        let opcode = periodic_opcode(side, side);
        assert_eq!(tile.ops.len(), 2);
        assert_eq!(opcode.ops.len(), 1);
        assert!(!vvf_gbr::ir2::discriminates(&opcode));
        assert!(vvf_gbr::ir2::discriminates(&tile));
        let tile_bytes = serde_json::to_vec(&tile).expect("tile json");
        let opcode_bytes = serde_json::to_vec(&opcode).expect("opcode json");
        let r1 = serde_json::to_vec(&candidate(side, side)).expect("r1 json");
        assert_eq!(r1.len(), bytes);
        let RepresentationCount(count) = r1_len(&candidate(side, side));
        assert_eq!(count, instructions);
        assert!(tile_bytes.len() * 10 < bytes);
        assert!(opcode_bytes.len() * 10 < bytes);
        assert!(parse_candidate(&tile_bytes).is_err());
    }
}

struct RepresentationCount(usize);

fn r1_len(candidate: &vvf_gbr::protocol::Candidate) -> RepresentationCount {
    match &candidate.result {
        vvf_gbr::protocol::Representation::R1 { instructions } => {
            RepresentationCount(instructions.len())
        }
        _ => RepresentationCount(0),
    }
}

#[test]
fn coverage_hole_and_ramp_overflow_are_rejected() {
    let hole = Programme {
        width: 4,
        height: 2,
        frames: 1,
        ops: vec![Op::Ramp2d {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            origin: [1, 2, 3],
            step_x: [0; 3],
            step_y: [0; 3],
        }],
    };
    assert_err(execute(&hole), "GBR IR2 coverage");
    let overflow = Programme {
        width: 2,
        height: 1,
        frames: 1,
        ops: vec![Op::Ramp2d {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            origin: [255, 0, 0],
            step_x: [1, 0, 0],
            step_y: [0; 3],
        }],
    };
    assert_err(execute(&overflow), "GBR IR2 value");
}

#[test]
fn subprogram_stamps_a_one_row_ramp() {
    let programme = Programme {
        width: 4,
        height: 4,
        frames: 1,
        ops: vec![Op::Subprogram {
            tile_height: 1,
            count: 4,
            body: vec![Op::Ramp2d {
                x: 0,
                y: 0,
                width: 4,
                height: 1,
                origin: [1, 0, 0],
                step_x: [1, 0, 0],
                step_y: [0; 3],
            }],
        }],
    };
    let got = execute(&programme).expect("subprogram");
    let row = [[1, 0, 0], [2, 0, 0], [3, 0, 0], [4, 0, 0]];
    for y in 0..4 {
        assert_eq!(&got[y * 4..(y + 1) * 4], &row);
    }
}

#[test]
fn nested_subprogram_is_rejected() {
    let programme = Programme {
        width: 2,
        height: 2,
        frames: 1,
        ops: vec![Op::Subprogram {
            tile_height: 1,
            count: 2,
            body: vec![Op::Subprogram {
                tile_height: 1,
                count: 1,
                body: vec![Op::Patch {
                    pixels: vec![PatchPixel {
                        index: 0,
                        rgb: [1, 0, 0],
                    }],
                }],
            }],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 subprogram");
}

#[test]
fn repeat2d_rejects_an_unwritten_source_tile() {
    let programme = Programme {
        width: 4,
        height: 4,
        frames: 1,
        ops: vec![Op::Repeat2d {
            period_w: 2,
            period_h: 2,
        }],
    };
    assert_err(execute(&programme), "GBR IR2 repeat2d");
}

#[test]
fn temporal_copy_repeats_the_first_frame() {
    let programme = Programme {
        width: 4,
        height: 2,
        frames: 2,
        ops: vec![
            Op::AffineField {
                origin: [4, 5, 6],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::TemporalCopy { source_frame: 0 },
        ],
    };
    let got = execute(&programme).expect("temporal");
    assert_eq!(got.len(), 16);
    assert!(got.iter().all(|pixel| *pixel == [4, 5, 6]));
}

#[test]
fn patch_overwrites_one_pixel() {
    let programme = Programme {
        width: 2,
        height: 1,
        frames: 1,
        ops: vec![
            Op::AffineField {
                origin: [1, 1, 1],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::Patch {
                pixels: vec![PatchPixel {
                    index: 1,
                    rgb: [9, 8, 7],
                }],
            },
        ],
    };
    let got = execute(&programme).expect("patch");
    assert_eq!(got, vec![[1, 1, 1], [9, 8, 7]]);
}

#[test]
fn copy_rect_fills_the_other_half() {
    let programme = Programme {
        width: 4,
        height: 2,
        frames: 1,
        ops: vec![
            Op::Ramp2d {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                origin: [1, 2, 3],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::CopyRect {
                src_x: 0,
                src_y: 0,
                width: 2,
                height: 2,
                dst_x: 2,
                dst_y: 0,
            },
        ],
    };
    let got = execute(&programme).expect("copy rect");
    assert!(got.iter().all(|pixel| *pixel == [1, 2, 3]));
}

#[test]
fn copy_strided_fills_and_patches_holes() {
    let contiguous = Programme {
        width: 8,
        height: 1,
        frames: 1,
        ops: vec![
            Op::Ramp2d {
                x: 0,
                y: 0,
                width: 4,
                height: 1,
                origin: [1, 0, 0],
                step_x: [1, 0, 0],
                step_y: [0; 3],
            },
            Op::CopyStrided {
                src: 0,
                count: 4,
                origin: 4,
                stride: 1,
            },
        ],
    };
    let got = execute(&contiguous).expect("stride 1");
    assert_eq!(
        got,
        vec![
            [1, 0, 0],
            [2, 0, 0],
            [3, 0, 0],
            [4, 0, 0],
            [1, 0, 0],
            [2, 0, 0],
            [3, 0, 0],
            [4, 0, 0],
        ]
    );

    let holes = Programme {
        width: 8,
        height: 1,
        frames: 1,
        ops: vec![
            Op::Patch {
                pixels: vec![
                    PatchPixel {
                        index: 0,
                        rgb: [1, 0, 0],
                    },
                    PatchPixel {
                        index: 1,
                        rgb: [2, 0, 0],
                    },
                    PatchPixel {
                        index: 2,
                        rgb: [3, 0, 0],
                    },
                ],
            },
            Op::CopyStrided {
                src: 0,
                count: 3,
                origin: 3,
                stride: 2,
            },
            Op::Patch {
                pixels: vec![
                    PatchPixel {
                        index: 4,
                        rgb: [4, 0, 0],
                    },
                    PatchPixel {
                        index: 6,
                        rgb: [6, 0, 0],
                    },
                ],
            },
        ],
    };
    let got = execute(&holes).expect("stride 2");
    assert_eq!(
        got,
        vec![
            [1, 0, 0],
            [2, 0, 0],
            [3, 0, 0],
            [1, 0, 0],
            [4, 0, 0],
            [2, 0, 0],
            [6, 0, 0],
            [3, 0, 0],
        ]
    );
}

#[test]
fn repeat_extends_a_span() {
    let programme = Programme {
        width: 8,
        height: 1,
        frames: 1,
        ops: vec![
            Op::Ramp2d {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
                origin: [9, 0, 0],
                step_x: [1, 0, 0],
                step_y: [0; 3],
            },
            Op::Repeat {
                start: 0,
                count: 2,
                times: 3,
            },
        ],
    };
    let got = execute(&programme).expect("repeat");
    assert_eq!(
        got,
        vec![
            [9, 0, 0],
            [10, 0, 0],
            [9, 0, 0],
            [10, 0, 0],
            [9, 0, 0],
            [10, 0, 0],
            [9, 0, 0],
            [10, 0, 0],
        ]
    );
}

#[test]
fn store_cap_is_independent_of_programme_length() {
    let programme = Programme {
        width: 1,
        height: 1,
        frames: 1,
        ops: vec![
            Op::AffineField {
                origin: [1, 2, 3],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::Patch {
                pixels: vec![
                    PatchPixel {
                        index: 0,
                        rgb: [1, 2, 3],
                    },
                    PatchPixel {
                        index: 0,
                        rgb: [1, 2, 3],
                    },
                ],
            },
        ],
    };
    assert_err(execute(&programme), "GBR IR2 stores");
}

#[test]
fn discover_periodic_square_returns_affine_and_opcode_only() {
    let pixels = paint(64, 64, periodic::rgb);
    let discovery = discover_frame(&pixels, 64, 64).expect("discover");
    let found = labels(&discovery);
    assert!(found.iter().any(|label| label == "affine_field"));
    assert!(found.iter().any(|label| label == "periodic_field"));
    assert!(found.iter().all(|label| !label.contains("repeat_2d")));
    assert!(discovery.periodic_r1);
    for programme in &discovery.programmes {
        assert_eq!(execute(programme).expect("exact"), pixels);
    }
}

#[test]
fn discover_noise_is_empty_and_large_noise_is_not_materialised() {
    let small = paint(16, 16, noise_at);
    let discovery = discover_frame(&small, 16, 16).expect("noise");
    assert!(
        discovery.programmes.is_empty(),
        "{}",
        labels(&discovery).join(",")
    );
    assert!(discovery.r1_bytes.unwrap_or(0) > 0);
    assert_eq!(discovery.unstructured_pixels, None);

    let large = paint(80, 52, noise_at);
    let discovery = discover_frame(&large, 80, 52).expect("large noise");
    assert!(discovery.programmes.is_empty());
    assert_eq!(discovery.unstructured_pixels, Some(80 * 52));
    assert_eq!(discovery.r1_bytes, None);
    assert_eq!(discovery.r1_instructions, None);
}

#[test]
fn discover_split_and_sparse_and_repeated_row() {
    let split = paint(8, 4, |x, _| if x < 4 { [1, 2, 3] } else { [4, 5, 6] });
    let discovery = discover_frame(&split, 8, 4).expect("split");
    assert!(labels(&discovery)
        .iter()
        .any(|label| label.contains("ramp_2d")));
    assert_eq!(
        execute(discovery.programmes.first().expect("programme")).expect("split exact"),
        split
    );

    let mut sparse = paint(8, 8, |x, y| [x as u8, y as u8, 0]);
    sparse[3 * 8 + 4] = [9, 9, 9];
    sparse[2 * 8 + 6] = [8, 8, 8];
    let discovery = discover_frame(&sparse, 8, 8).expect("sparse");
    let programme = discovery
        .programmes
        .iter()
        .find(|programme| vvf_gbr::ir2::op_label(programme).contains("patch"))
        .expect("patch candidate");
    let Op::Patch { pixels } = programme.ops.last().expect("patch op") else {
        unreachable!("label selected a patch programme");
    };
    for pixel in pixels {
        assert!(pixel.index != 0 && pixel.index != 1 && pixel.index != 8);
    }
    assert_eq!(execute(programme).expect("sparse exact"), sparse);

    let repeated = paint(8, 3, |x, _| match x % 4 {
        0 => [10, 0, 1],
        1 => [11, 0, 1],
        2 => [10, 0, 1],
        _ => [12, 0, 1],
    });
    let discovery = discover_frame(&repeated, 8, 3).expect("repeated");
    assert!(labels(&discovery)
        .iter()
        .any(|label| label.contains("repeat_2d")));
    let programme = discovery
        .programmes
        .iter()
        .find(|programme| vvf_gbr::ir2::op_label(programme).contains("repeat"))
        .expect("repeated candidate");
    assert_eq!(execute(programme).expect("repeated exact"), repeated);
}

#[test]
fn discover_temporal_still_appends_one_copy() {
    let frame = paint(4, 4, |_, _| [3, 4, 5]);
    let discovery = discover_frames(&[frame.clone(), frame.clone()], 4, 4).expect("temporal");
    assert!(discovery.temporal);
    assert_eq!(discovery.r1_covers_frames, 1);
    assert_eq!(discovery.source_frames, 2);
    assert!(discovery.programmes.iter().all(|programme| {
        programme.frames == 2
            && matches!(
                programme.ops.last(),
                Some(Op::TemporalCopy { source_frame: 0 })
            )
    }));
    let got = execute(discovery.programmes.first().expect("programme")).expect("frames");
    assert_eq!(&got[..16], frame.as_slice());
    assert_eq!(&got[16..], frame.as_slice());
}

#[test]
fn native_constant_field_decodes_equal() {
    let pixels = vec![[9, 8, 7]; 64];
    let video = Video {
        width: 8,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![pixels.clone()],
    };
    let field = vvf_gbr::native::native_field(&video).expect("native");
    assert_eq!(field.pixels, 64);
    assert_eq!(field.gates, 64);
    assert!(field.plan_is_single_shot);
    let decoded = Decoder::new(field.programme, Limits::default())
        .expect("decoder")
        .decode_frame(0)
        .expect("frame");
    assert_eq!(decoded, pixels);
}

#[test]
fn persistent_span_copies_frame_zero_and_emits_in_order() {
    let programme = Programme {
        width: 4,
        height: 2,
        frames: 4,
        ops: vec![
            Op::AffineField {
                origin: [4, 5, 6],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::TemporalCopy { source_frame: 0 },
            Op::TemporalCopy { source_frame: 1 },
            Op::TemporalCopy { source_frame: 0 },
        ],
    };
    let mut order = Vec::new();
    let mut seen = 0usize;
    execute_progressive(&programme, |index, frame| {
        assert_eq!(frame.len(), 8);
        assert!(frame.iter().all(|pixel| *pixel == [4, 5, 6]));
        order.push(index);
        seen += 1;
        assert_eq!(seen, order.len());
        Ok(())
    })
    .expect("progressive");
    assert_eq!(order, vec![0, 1, 2, 3]);
    let got = execute(&programme).expect("materialised");
    assert_eq!(got.len(), 32);
    assert!(got.iter().all(|pixel| *pixel == [4, 5, 6]));
}

#[test]
fn frame_count_stops_at_the_candidate_span() {
    let programme = Programme {
        width: 1,
        height: 1,
        frames: MAX_FRAMES + 1,
        ops: vec![Op::AffineField {
            origin: [1, 2, 3],
            step_x: [0; 3],
            step_y: [0; 3],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 frames");
}

#[test]
fn temporal_ramp_repaints_the_retained_frame() {
    let programme = Programme {
        width: 4,
        height: 2,
        frames: 3,
        ops: vec![Op::TemporalRamp {
            origin: [10, 20, 30],
            step_x: [1, 0, 0],
            step_y: [0, 2, 0],
            step_frame: [0, 0, 3],
        }],
    };
    let mut order = Vec::new();
    execute_progressive(&programme, |index, frame| {
        assert_eq!(frame.len(), 8);
        for (offset, pixel) in frame.iter().enumerate() {
            let x = offset % 4;
            let y = offset / 4;
            assert_eq!(
                *pixel,
                [(10 + x) as u8, (20 + 2 * y) as u8, (30 + 3 * index) as u8]
            );
        }
        order.push(index);
        Ok(())
    })
    .expect("progressive");
    assert_eq!(order, vec![0, 1, 2]);
    let got = execute(&programme).expect("materialised");
    assert_eq!(got.len(), 24);
    assert_eq!(got[0], [10, 20, 30]);
    assert_eq!(got[23], [13, 22, 36]);
}

#[test]
fn temporal_ramp_rejects_a_channel_past_u8() {
    let programme = Programme {
        width: 1,
        height: 1,
        frames: 2,
        ops: vec![Op::TemporalRamp {
            origin: [250, 0, 0],
            step_x: [0; 3],
            step_y: [0; 3],
            step_frame: [10, 0, 0],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 value");
}

#[test]
fn two_affine_frames_with_a_uniform_step_discover_a_ramp() {
    let first = paint(4, 2, |x, y| [(10 + x) as u8, (20 + y) as u8, 7]);
    let second = paint(4, 2, |x, y| [(11 + x) as u8, (20 + y) as u8, 9]);
    let discovery = discover_frames(&[first.clone(), second.clone()], 4, 2).expect("ramp");
    assert!(discovery.temporal);
    assert_eq!(discovery.programmes.len(), 1);
    assert_eq!(discovery.programmes[0].frames, 2);
    assert_eq!(discovery.r1_covers_frames, 1);
    match discovery.programmes[0].ops.as_slice() {
        [Op::TemporalRamp { step_frame, .. }] => assert_eq!(*step_frame, [1, 0, 2]),
        _ => unreachable!("expected one temporal ramp"),
    }
    let got = execute(discovery.programmes.first().expect("programme")).expect("frames");
    assert_eq!(&got[..8], first.as_slice());
    assert_eq!(&got[8..], second.as_slice());
}

#[test]
fn a_non_uniform_change_stays_unstructured() {
    let first = paint(4, 2, |_, _| [4, 5, 6]);
    let mut second = first.clone();
    second[3] = [9, 5, 6];
    let discovery = discover_frames(&[first, second], 4, 2).expect("noise step");
    assert!(discovery.programmes.is_empty());
    assert_eq!(discovery.unstructured_pixels, Some(16));
}

#[test]
fn temporal_shift_samples_frame_zero() {
    let programme = Programme {
        width: 4,
        height: 2,
        frames: 3,
        ops: vec![
            Op::AffineField {
                origin: [10, 20, 30],
                step_x: [1, 0, 0],
                step_y: [0, 1, 0],
            },
            Op::TemporalShift {
                dx: 1,
                dy: 0,
                fill: [9, 9, 9],
            },
        ],
    };
    let mut order = Vec::new();
    execute_progressive(&programme, |index, frame| {
        assert_eq!(frame.len(), 8);
        for (offset, pixel) in frame.iter().enumerate() {
            let x = offset % 4;
            let y = offset / 4;
            let expect = if x >= index as usize {
                [(10 + x - index as usize) as u8, (20 + y) as u8, 30]
            } else {
                [9, 9, 9]
            };
            assert_eq!(*pixel, expect);
        }
        order.push(index);
        Ok(())
    })
    .expect("progressive");
    assert_eq!(order, vec![0, 1, 2]);
    let got = execute(&programme).expect("materialised");
    assert_eq!(got.len(), 24);
    assert_eq!(got[16], [9, 9, 9]);
    assert_eq!(got[18], [10, 20, 30]);
}

#[test]
fn a_temporal_shift_on_a_blank_frame_is_rejected() {
    let programme = Programme {
        width: 2,
        height: 1,
        frames: 2,
        ops: vec![Op::TemporalShift {
            dx: 1,
            dy: 0,
            fill: [0, 0, 0],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 temporal");
}

#[test]
fn a_temporal_shift_in_a_subprogram_is_rejected() {
    let programme = Programme {
        width: 2,
        height: 2,
        frames: 1,
        ops: vec![Op::Subprogram {
            tile_height: 1,
            count: 2,
            body: vec![Op::TemporalShift {
                dx: 1,
                dy: 0,
                fill: [0, 0, 0],
            }],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 subprogram");
}

#[test]
fn two_frames_with_a_unique_shift_append_temporal_shift() {
    let first = paint(4, 2, |x, y| [(10 + x) as u8, (20 + y) as u8, 30]);
    let second = paint(4, 2, |x, y| {
        if x == 0 {
            [7, 7, 7]
        } else {
            first[y * 4 + (x - 1)]
        }
    });
    let discovery = discover_frames(&[first.clone(), second.clone()], 4, 2).expect("shift");
    assert!(discovery.temporal);
    assert_eq!(discovery.programmes.len(), 1);
    assert_eq!(discovery.programmes[0].frames, 2);
    assert_eq!(discovery.r1_covers_frames, 1);
    assert_eq!(discovery.unstructured_pixels, None);
    match discovery.programmes[0].ops.as_slice() {
        [Op::AffineField { .. }, Op::TemporalShift { dx, dy, fill }] => {
            assert_eq!(*dx, 1);
            assert_eq!(*dy, 0);
            assert_eq!(*fill, [7, 7, 7]);
        }
        _ => unreachable!("expected an affine field plus one temporal shift"),
    }
    let got = execute(discovery.programmes.first().expect("programme")).expect("frames");
    assert_eq!(&got[..8], first.as_slice());
    assert_eq!(&got[8..], second.as_slice());
}

#[test]
fn a_shift_outside_the_motion_window_stays_unstructured() {
    let width = 12;
    let height = 2;
    let first = paint(width, height, |x, y| [x as u8, y as u8, 4]);
    let second = paint(width, height, |x, y| {
        if x >= 9 {
            first[y * width + (x - 9)]
        } else {
            [3, 3, 3]
        }
    });
    let discovery =
        discover_frames(&[first, second], width as u32, height as u32).expect("wide shift");
    assert!(discovery.programmes.is_empty());
    assert_eq!(discovery.unstructured_pixels, Some(width * height * 2));
}

#[test]
fn several_motion_windows_stay_unstructured() {
    let first = paint(4, 2, |x, _| if x < 2 { [0, 0, 0] } else { [1, 0, 0] });
    let second = paint(4, 2, |_, _| [9, 9, 9]);
    let discovery = discover_frames(&[first, second], 4, 2).expect("ambiguous");
    assert!(discovery.programmes.is_empty());
    assert_eq!(discovery.unstructured_pixels, Some(16));
}

#[test]
fn a_shift_product_past_i32_is_rejected() {
    let programme = Programme {
        width: 1,
        height: 1,
        frames: 3,
        ops: vec![
            Op::AffineField {
                origin: [1, 2, 3],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::TemporalShift {
                dx: i32::MAX,
                dy: 0,
                fill: [0, 0, 0],
            },
        ],
    };
    assert_err(execute(&programme), "GBR IR2 range");
}

#[test]
fn a_zero_shift_repeats_frame_zero() {
    let programme = Programme {
        width: 2,
        height: 1,
        frames: 2,
        ops: vec![
            Op::AffineField {
                origin: [4, 5, 6],
                step_x: [1, 0, 0],
                step_y: [0; 3],
            },
            Op::TemporalShift {
                dx: 0,
                dy: 0,
                fill: [9, 9, 9],
            },
        ],
    };
    let got = execute(&programme).expect("zero shift");
    assert_eq!(got, vec![[4, 5, 6], [5, 5, 6], [4, 5, 6], [5, 5, 6]]);
}

#[test]
fn a_temporal_ramp_in_a_subprogram_is_rejected() {
    let programme = Programme {
        width: 2,
        height: 2,
        frames: 1,
        ops: vec![Op::Subprogram {
            tile_height: 1,
            count: 2,
            body: vec![Op::TemporalRamp {
                origin: [1, 2, 3],
                step_x: [0; 3],
                step_y: [0; 3],
                step_frame: [0; 3],
            }],
        }],
    };
    assert_err(execute(&programme), "GBR IR2 subprogram");
}

#[test]
fn a_short_copy_list_leaves_the_span_uncovered() {
    let programme = Programme {
        width: 2,
        height: 1,
        frames: 4,
        ops: vec![
            Op::AffineField {
                origin: [1, 1, 1],
                step_x: [0; 3],
                step_y: [0; 3],
            },
            Op::TemporalCopy { source_frame: 0 },
        ],
    };
    assert_err(execute(&programme), "GBR IR2 coverage");
}

fn noise_at(x: usize, y: usize) -> [u8; 3] {
    let mixed = x.wrapping_mul(13) ^ y.wrapping_mul(29) ^ x.wrapping_mul(y);
    [
        mixed as u8,
        mixed.rotate_left(5) as u8 ^ 0x5a,
        x.wrapping_add(y).wrapping_mul(x | 1) as u8,
    ]
}
