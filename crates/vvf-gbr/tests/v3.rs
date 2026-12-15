use vvf_core::{Rgb, Video};
use vvf_gbr::experimental;
use vvf_gbr::periodic::{self, mismatch};
use vvf_gbr::protocol::{parse_candidate, GateSpec, Task};
use vvf_gbr::v3::{self, Algorithm};
use vvf_gbr::verification::verify;

fn region(x: u32, y: u32, width: u32, height: u32) -> v3::Region {
    v3::Region {
        stream_id: v3::PERIODIC_STREAM,
        frame: 0,
        x,
        y,
        width,
        height,
    }
}

#[test]
fn sha256_matches_an_independent_header_then_pixels() {
    let region = region(0, 0, 1, 1);
    let got = v3::commit_pixels(Algorithm::Sha256, region, &[[1, 2, 3]]).unwrap();
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest;
    hasher.update(v3::header(&region));
    hasher.update([1, 2, 3]);
    assert_eq!(got.digest, hasher.finalize().as_slice());
}

#[test]
fn truncation_is_the_prefix_and_a_region_change_changes_the_digest() {
    let pixels = [[4, 5, 6], [7, 8, 9]];
    let full = v3::commit_pixels(Algorithm::Sha256, region(0, 0, 2, 1), &pixels).unwrap();
    let trunc = v3::commit_pixels(Algorithm::Sha256Trunc16, region(0, 0, 2, 1), &pixels).unwrap();
    assert_eq!(trunc.digest, &full.digest[..16]);
    let shifted = v3::commit_pixels(Algorithm::Sha256, region(1, 0, 2, 1), &pixels).unwrap();
    assert_ne!(shifted.digest, full.digest);
    let blake = v3::commit_pixels(Algorithm::Blake3, region(0, 0, 2, 1), &pixels).unwrap();
    assert_ne!(blake.digest, full.digest);
    assert!(Algorithm::Sha256.cryptographic());
    assert!(Algorithm::Sha256Trunc16.cryptographic());
    assert!(!Algorithm::Crc32.cryptographic());
}

#[test]
fn a_flipped_channel_fails_the_commitment() {
    let owned = region(0, 0, 8, 8);
    let commitment = v3::commit_closed_form(Algorithm::Sha256, owned).unwrap();
    let mut pixels = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            pixels.push(periodic::rgb(x, y));
        }
    }
    assert!(v3::accepts(&commitment, &pixels).unwrap());
    pixels[3][2] ^= 1;
    assert!(!v3::accepts(&commitment, &pixels).unwrap());
    commitment_with_short_digest_is_rejected(&commitment, &pixels);
}

fn commitment_with_short_digest_is_rejected(commitment: &v3::Commitment, pixels: &[Rgb]) {
    let mut broken = commitment.clone();
    broken.digest.pop();
    assert!(v3::accepts(&broken, pixels).is_err());
}

#[test]
fn closed_form_matches_execution_on_and_off_the_period_grid() {
    for (width, height) in [(64, 64), (320, 300), (3840, 2160)] {
        let pixels = experimental::execute_monolithic(width, height).unwrap();
        assert_eq!(mismatch(&pixels, width as usize), None);
        let region = region(0, 0, width, height);
        let encoder = v3::commit_closed_form(Algorithm::Sha256, region).unwrap();
        let executor = v3::commit_pixels(Algorithm::Sha256, region, &pixels).unwrap();
        assert_eq!(encoder.digest, executor.digest);
    }
}

#[test]
fn nonzero_origin_tile_matches_the_closed_form() {
    let frame = experimental::execute_monolithic(80, 70).unwrap();
    let tile = v3::tiles(80, 70, 64).unwrap().pop().unwrap();
    assert_eq!((tile.x, tile.y, tile.width, tile.height), (64, 64, 16, 6));
    let region = tile.region(v3::PERIODIC_STREAM, 0);
    let from_frame = v3::commit_rect(Algorithm::Sha256, region, &frame, 80).unwrap();
    let from_form = v3::commit_closed_form(Algorithm::Sha256, region).unwrap();
    assert_eq!(from_frame.digest, from_form.digest);
}

#[test]
fn uhd_tile_grid_matches_the_gbr002_unit_counts() {
    let fine = v3::tiles(3840, 2160, 64).unwrap();
    assert_eq!(fine.len(), 2040);
    let last = fine.last().unwrap();
    assert_eq!(
        (last.x, last.y, last.width, last.height),
        (3776, 2112, 64, 48)
    );
    let coarse = v3::tiles(3840, 2160, 256).unwrap();
    assert_eq!(coarse.len(), 135);
    let last = coarse.last().unwrap();
    assert_eq!(
        (last.x, last.y, last.width, last.height),
        (3584, 2048, 256, 112)
    );
    assert_eq!(v3::quadrants(3840, 2160).unwrap().len(), 4);
    assert_eq!(
        v3::overhead(2040, 16, v3::ASSUMED_UHD_COMPRESSED_FRAME_BYTES)
            .unwrap()
            .added_bytes,
        32_640
    );
    assert_eq!(
        v3::overhead(135, 16, v3::ASSUMED_UHD_COMPRESSED_FRAME_BYTES)
            .unwrap()
            .added_bytes,
        2_160
    );
    assert_eq!(
        v3::overhead(1, 16, v3::ASSUMED_UHD_COMPRESSED_FRAME_BYTES)
            .unwrap()
            .added_bytes,
        16
    );
    assert_eq!(v3::explicit_sidecar_bytes(2040, 16).unwrap(), 65_312);
}

#[test]
fn root_changes_when_one_leaf_changes() {
    let leaves = [
        v3::commit_closed_form(Algorithm::Sha256, region(0, 0, 8, 8)).unwrap(),
        v3::commit_closed_form(Algorithm::Sha256, region(8, 0, 8, 8)).unwrap(),
    ];
    let refs = [leaves[0].digest.as_slice(), leaves[1].digest.as_slice()];
    let root = v3::root(&v3::PERIODIC_STREAM, 0, &refs).unwrap();
    let mut flipped = leaves[1].digest.clone();
    flipped[0] ^= 1;
    let changed = v3::root(
        &v3::PERIODIC_STREAM,
        0,
        &[leaves[0].digest.as_slice(), flipped.as_slice()],
    )
    .unwrap();
    assert_ne!(root, changed);
    assert!(v3::root(&v3::PERIODIC_STREAM, 0, &[]).is_err());
}

#[test]
fn crc_scan_stops_on_the_tampered_tile() {
    let frame = experimental::execute_monolithic(128, 64).unwrap();
    let leaves =
        v3::commit_tiles(Algorithm::Crc32, v3::PERIODIC_STREAM, 0, &frame, 128, 64).unwrap();
    assert_eq!(leaves.len(), 2);
    assert_eq!(v3::first_mismatch(&leaves, &frame, 128).unwrap(), None);
    let mut tampered = frame.clone();
    tampered[64][0] ^= 1;
    assert_eq!(
        v3::first_mismatch(&leaves, &tampered, 128).unwrap(),
        Some(1)
    );
}

#[test]
fn fused_row_band_matches_the_buffer_digest() {
    let (pixels, fused) = v3::fuse_periodic_row_band(320, 300, Algorithm::Sha256).unwrap();
    let monolithic = experimental::execute_monolithic(320, 300).unwrap();
    assert_eq!(pixels, monolithic);
    let separate = v3::commit_pixels(Algorithm::Sha256, region(0, 0, 320, 300), &pixels).unwrap();
    assert_eq!(fused.digest, separate.digest);
}

#[test]
fn the_candidate_document_cannot_carry_a_digest() {
    let candidate = periodic::candidate(64, 64);
    let mut value = serde_json::to_value(&candidate).unwrap();
    value["digest"] = serde_json::json!("ab".repeat(32));
    let bytes = serde_json::to_vec(&value).unwrap();
    assert!(parse_candidate(&bytes).is_err());
}

#[test]
fn verify_stays_on_full_canonical_decode() {
    let task = Task {
        id: "test".into(),
        width: 2,
        height: 2,
        frames: 1,
        gates: vec![GateSpec::Constant { rgb: [1, 2, 3] }; 4],
    };
    let candidate = vvf_gbr::protocol::Candidate {
        task_id: "test".into(),
        width: 2,
        height: 2,
        frames: 1,
        result: vvf_gbr::protocol::Representation::R1 {
            instructions: vec![
                vvf_gbr::protocol::Instruction::Span {
                    count: 2,
                    rgb: [1, 2, 3],
                },
                vvf_gbr::protocol::Instruction::Copy { start: 0, count: 2 },
            ],
        },
    };
    let measurement = verify(&task, &candidate, None).unwrap();
    assert!(measurement.exact);
    assert_eq!(measurement.validation, "V2_full_canonical_decode");
    assert!(!measurement.live_accelerator_eligible);
}

#[test]
fn a_large_commitment_leaves_the_production_cap_in_place() {
    let commitment = v3::commit_closed_form(Algorithm::Crc32, region(0, 0, 2048, 2048)).unwrap();
    assert_eq!(commitment.digest.len(), 4);
    let task = Task {
        id: "periodic-2048x2048-f1".into(),
        width: 2048,
        height: 2048,
        frames: 1,
        gates: Vec::new(),
    };
    let err = task.pixels().unwrap_err();
    assert!(err.to_string().contains("GBR task shape"));
}

#[test]
fn the_gbr_e_source_digest_has_no_region_header() {
    let video = Video {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[9, 8, 7]]],
    };
    let source = vvf_gbr::gbr_e::commitment(&video);
    let regional = v3::commit_pixels(Algorithm::Sha256, region(0, 0, 1, 1), &[[9, 8, 7]]).unwrap();
    assert_ne!(source.as_slice(), regional.digest.as_slice());
}
