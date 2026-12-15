use vvf_gbr::experimental::{self, MAX_HEIGHT, MAX_PIXELS, MAX_WIDTH};
use vvf_gbr::periodic::{self, candidate, mismatch};
use vvf_gbr::protocol::Representation;
use vvf_gbr::protocol::{GateSpec, Task};
use vvf_gbr::sandbox::execute;

fn production_task(width: u32, height: u32) -> Task {
    Task {
        id: format!("periodic-{width}x{height}-f1"),
        width,
        height,
        frames: 1,
        gates: vec![GateSpec::Constant { rgb: [0, 0, 0] }; 1],
    }
}

#[test]
fn production_sandbox_still_rejects_blocks_above_1024() {
    for (width, height) in [(2048, 2048), (4096, 4096), (3840, 2160)] {
        let error = production_task(width, height).pixels().unwrap_err();
        assert!(
            error.to_string().contains("GBR task shape"),
            "{width}x{height}: {error}"
        );
    }
}

#[test]
fn experimental_profile_admits_the_measurement_ladder_only() {
    assert!(experimental::admit(4096, 4096).is_ok());
    assert!(experimental::admit(3840, 2160).is_ok());
    assert_eq!(
        experimental::admit(MAX_WIDTH, MAX_HEIGHT).unwrap(),
        MAX_PIXELS
    );
    assert!(experimental::admit(MAX_WIDTH, MAX_HEIGHT + 1).is_err());
    assert!(experimental::admit(MAX_WIDTH + 1, 1).is_err());
    assert!(experimental::admit(0, 256).is_err());
}

#[test]
fn baseline_programmes_keep_their_instruction_counts_and_json_size() {
    let cases = [
        (1024u32, 1536usize, 68_568usize),
        (2048, 2816, 122_313),
        (4096, 5120, 219_271),
    ];
    for (side, instructions, bytes) in cases {
        let candidate = candidate(side, side);
        let Representation::R1 {
            instructions: programme,
        } = &candidate.result
        else {
            panic!("R1");
        };
        assert_eq!(programme.len(), instructions, "{side}");
        let encoded = serde_json::to_vec(&candidate).unwrap();
        assert_eq!(encoded.len(), bytes, "{side}");
        assert!(vvf_gbr::protocol::parse_candidate(&encoded).is_ok());
    }
}

#[test]
fn experimental_executor_matches_the_admission_sandbox_at_512() {
    let side = 512u32;
    let task = Task {
        id: format!("periodic-{side}x{side}-f1"),
        width: side,
        height: side,
        frames: 1,
        gates: vec![GateSpec::Constant { rgb: [0, 0, 0] }; (side * side) as usize],
    };
    let candidate = candidate(side, side);
    let admitted = execute(&task, &candidate, None).unwrap();
    let experimental = experimental::execute_monolithic(side, side).unwrap();
    assert_eq!(admitted, experimental);
    assert_eq!(mismatch(&experimental, side as usize), None);
}

#[test]
fn tiles_from_a_nonzero_origin_match_the_closed_form() {
    let width = 256u32;
    let height = 800u32;
    let monolithic = experimental::execute_monolithic(width, height).unwrap();
    let tiles = experimental::execute_tiles(width, height, 500).unwrap();
    assert_eq!(tiles, monolithic);
    assert_eq!(mismatch(&tiles, width as usize), None);
}

#[test]
fn row_band_and_tiles_match_the_closed_form_off_the_period_grid() {
    let width = 320u32;
    let height = 300u32;
    let monolithic = experimental::execute_monolithic(width, height).unwrap();
    let band = experimental::execute_row_band(width, height).unwrap();
    let tiles = experimental::execute_tiles(width, height, 100).unwrap();
    assert_eq!(mismatch(&monolithic, width as usize), None);
    assert_eq!(band, monolithic);
    assert_eq!(tiles, monolithic);
}

#[test]
fn uhd_programme_is_not_a_rerun_of_the_4096_programme() {
    let programme = periodic::programme(3840, 2160);
    assert_ne!(programme.len(), 5120);
    let pixels = experimental::execute_monolithic(3840, 2160).unwrap();
    assert_eq!(pixels.len(), 3840 * 2160);
    assert_eq!(mismatch(&pixels, 3840), None);
}
