#![cfg(feature = "distributed")]
//! Actual brick compilation plus simulated assignment faults. No sockets.
use std::io::Cursor;
use vvf_compiler::{
    tiled::{compile_brick, encode_tiled, tile_video, verify_brick},
    SceneCompileOptions,
};
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_core::{tiled::TilePlan, Limits, Video};
use vvf_decoder::tiled::TiledDecoder;
use vvf_execution::{
    distributed::{TaskBoundary, TaskGraph},
    leases::LeaseCoordinator,
    protocol::{
        read_frame_checked, write_frame, Envelope, FrameLimits, MessageType, SequenceGuard, VERSION,
    },
    result_store::ResultStore,
};

fn recovered_encoding(video: &Video, workers: u8, reverse: bool) -> Vec<u8> {
    let limits = Limits::default();
    let plan = TilePlan::new(
        video.width,
        video.height,
        video.frames.len() as u32,
        video.width.div_ceil(2),
        video.height.div_ceil(2),
        (video.frames.len() as u32).div_ceil(2),
        &limits,
    )
    .unwrap();
    let graph = TaskGraph::new(
        (0..plan.brick_count())
            .map(|i| TaskBoundary {
                id: i as u64,
                dependencies: vec![],
                canonical_position: i as u32,
                memory_bytes: 1 << 20,
                compute_units: 1,
            })
            .collect(),
        plan.brick_count(),
        0,
    )
    .unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, [7; 16], 100, 0).unwrap();
    // Lose the first worker at the deadline, then reassign; its old response
    // must fail even though its task identifier and operation would be valid.
    let lost = coordinator.reserve(0, [99; 16], 10, 0).unwrap();
    assert_eq!(coordinator.expire(10).unwrap(), [0]);
    let mut ids = coordinator.ready(10).unwrap();
    if reverse {
        ids.reverse();
    }
    let mut results = ResultStore::new(
        graph.canonical_order(),
        plan.brick_count(),
        1 << 20,
        plan.brick_count() * (1 << 20),
    )
    .unwrap();
    let mut stream = Vec::new();
    let mut guard = SequenceGuard::new([8; 16]);
    for (sequence, id) in ids.into_iter().enumerate() {
        let assignment = coordinator
            .reserve(id, [(id as u8 % workers) + 1; 16], 100, 11)
            .unwrap()
            .assignment;
        let (tile, window) = plan.brick(id as usize);
        let (start, end) = plan.window(window);
        let samples = tile_video(
            &video.frames[start as usize..end as usize],
            video.width,
            plan.tile(tile),
            video.timebase_num,
            video.timebase_den,
            &limits,
        )
        .unwrap();
        let bytes = compile_brick(&samples, &SceneCompileOptions::default(), &limits).unwrap();
        // Exercise the envelope around an actual result, over an in-memory
        // reliable stream; no authentication or canonical CBOR is implied.
        stream.clear();
        let envelope = Envelope {
            version: VERSION,
            message_type: MessageType::TaskResult,
            flags: 0,
            session_id: [8; 16],
            job_id: [7; 16],
            sequence: sequence as u64,
            payload_length: bytes.len() as u32,
        };
        write_frame(
            &mut stream,
            envelope,
            &bytes,
            VERSION,
            FrameLimits::default(),
        )
        .unwrap();
        let (header, payload, permit) = read_frame_checked(
            &mut Cursor::new(&stream),
            VERSION,
            FrameLimits::default(),
            &guard,
        )
        .unwrap();
        assert_eq!(header.job_id, assignment.job);
        verify_brick(&payload, &samples, 0, &limits).unwrap();
        guard.commit(permit).unwrap();
        assert!(results.can_insert(id, payload.capacity()).unwrap());
        assert!(coordinator.accept_verified(lost.assignment, 11).is_err());
        let repeated = payload.clone();
        assert!(results
            .accept_result(&mut coordinator, assignment, 11, payload)
            .unwrap());
        assert!(!results
            .accept_result(&mut coordinator, assignment, 11, repeated)
            .unwrap());
    }
    assert!(coordinator.is_complete());
    let mut writer = TiledWriter::new(
        Vec::new(),
        plan,
        video.timebase_num,
        video.timebase_den,
        &limits,
    )
    .unwrap();
    while let Some((_, bytes)) = results.pop_next() {
        writer.append_brick(&bytes).unwrap();
    }
    assert!(results.is_drained());
    let bytes = writer.finish().unwrap();
    let source = TiledFile::open(Cursor::new(&bytes), &limits).unwrap();
    let output = TiledDecoder::new(source, limits)
        .unwrap()
        .decode_sequence(0, plan.frame_count)
        .unwrap();
    assert_eq!(output.frames, video.frames);
    let baseline = encode_tiled(video, &plan, &SceneCompileOptions::default(), &limits).unwrap();
    assert_eq!(bytes, baseline);
    bytes
}

#[test]
fn expired_workers_retries_and_arrival_order_preserve_real_codec_output() {
    for fixture in ["static", "cut", "noise", "moving", "illumination"] {
        let video = vvf_verify::synthetic(fixture).unwrap();
        assert_eq!(
            recovered_encoding(&video, 1, false),
            recovered_encoding(&video, 3, true)
        );
    }
}

#[test]
fn source_verification_binds_geometry_timebase_and_entire_timeline() {
    let limits = Limits::default();
    let video = vvf_verify::synthetic("static").unwrap();
    let bytes = compile_brick(&video, &SceneCompileOptions::default(), &limits).unwrap();
    verify_brick(&bytes, &video, 0, &limits).unwrap();
    let mut wrong = video.clone();
    // Same flattened samples but wrong spatial geometry is not equivalent.
    wrong.width *= 2;
    wrong.height /= 2;
    assert!(verify_brick(&bytes, &wrong, 0, &limits).is_err());
    let mut wrong = video.clone();
    wrong.timebase_den += 1;
    assert!(verify_brick(&bytes, &wrong, 0, &limits).is_err());
    let mut prefix = video.clone();
    prefix.frames.pop();
    assert!(verify_brick(&bytes, &prefix, 0, &limits).is_err());
    let mut corrupt = video.clone();
    corrupt.frames[0][0][0] ^= 255;
    assert!(verify_brick(&bytes, &corrupt, 0, &limits).is_err());
}
