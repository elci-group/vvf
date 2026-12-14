use vvf_gbr::{protocol::*, sandbox::execute, scheduler::Estimate, verification::verify};

fn task() -> Task {
    Task {
        id: "test".into(),
        width: 2,
        height: 2,
        frames: 1,
        gates: vec![GateSpec::Constant { rgb: [1, 2, 3] }; 4],
    }
}

fn candidate(result: Representation) -> Candidate {
    Candidate {
        task_id: "test".into(),
        width: 2,
        height: 2,
        frames: 1,
        result,
    }
}

#[test]
fn canonical_comparison_rejects_one_bad_channel() {
    let mut pixels = task().oracle().unwrap();
    pixels[3][2] += 1;
    let measurement = verify(&task(), &candidate(Representation::R0 { pixels }), None).unwrap();
    assert!(!measurement.exact);
    assert_eq!(measurement.matching_channels, 11);
    assert!(!measurement.live_accelerator_eligible);
}

#[test]
fn bounded_programme_can_be_structurally_valid_but_mathematically_wrong() {
    let c = candidate(Representation::R1 {
        instructions: vec![Instruction::Span {
            count: 4,
            rgb: [9; 3],
        }],
    });
    assert!(execute(&task(), &c, None).is_ok());
    assert!(!verify(&task(), &c, None).unwrap().exact);
}

#[test]
fn exact_programme_and_sparse_correction_pass_reference_check() {
    let c = candidate(Representation::R1 {
        instructions: vec![
            Instruction::Span {
                count: 2,
                rgb: [1, 2, 3],
            },
            Instruction::Copy { start: 0, count: 2 },
        ],
    });
    assert!(verify(&task(), &c, None).unwrap().exact);
    let c = candidate(Representation::R3 {
        corrections: vec![Correction {
            index: 0,
            delta: [1, 2, 3],
        }],
    });
    let base = [[0; 3], [1, 2, 3], [1, 2, 3], [1, 2, 3]];
    assert!(verify(&task(), &c, Some(&base)).unwrap().exact);
    assert!(execute(&task(), &c, None).is_err());
}

#[test]
fn programmes_reject_overflow_incomplete_and_forward_copy() {
    for instructions in [
        vec![Instruction::Span {
            count: usize::MAX,
            rgb: [0; 3],
        }],
        vec![Instruction::Span {
            count: 3,
            rgb: [0; 3],
        }],
        vec![Instruction::Copy {
            start: usize::MAX,
            count: 1,
        }],
        vec![Instruction::Copy { start: 0, count: 4 }],
        vec![Instruction::Ramp {
            count: 4,
            first: [255; 3],
            step: [1; 3],
        }],
        vec![Instruction::Ramp {
            count: 4,
            first: [0; 3],
            step: [-1; 3],
        }],
    ] {
        assert!(execute(
            &task(),
            &candidate(Representation::R1 { instructions }),
            None
        )
        .is_err());
    }
}

#[test]
fn corrections_reject_duplicates_unsorted_and_out_of_range() {
    for corrections in [
        vec![Correction {
            index: 0,
            delta: [-2; 3],
        }],
        vec![Correction {
            index: 4,
            delta: [0; 3],
        }],
        vec![
            Correction {
                index: 0,
                delta: [0; 3],
            },
            Correction {
                index: 0,
                delta: [0; 3],
            },
        ],
        vec![
            Correction {
                index: 1,
                delta: [0; 3],
            },
            Correction {
                index: 0,
                delta: [0; 3],
            },
        ],
    ] {
        assert!(execute(
            &task(),
            &candidate(Representation::R3 { corrections }),
            Some(&[[1; 3]; 4])
        )
        .is_err());
    }
}

#[test]
fn replay_binding_and_bounded_parser_fail_closed() {
    let mut c = candidate(Representation::R0 {
        pixels: vec![[1, 2, 3]; 4],
    });
    c.task_id = "other".into();
    assert!(execute(&task(), &c, None).is_err());
    assert!(parse_candidate(&vec![b' '; MAX_RESPONSE_BYTES + 1]).is_err());
    assert!(parse_candidate(br#"{"task_id":"test","width":2,"height":2,"frames":1,"result":{"type":"r0","pixels":[]},"extra":0}"#).is_err());
    assert!(parse_candidate(br#"{"task_id":"test","width":2,"height":2,"frames":1,"result":{"type":"r0","pixels":[[256,0,0]]}}"#).is_err());
}

#[test]
fn temporal_oracle_uses_canonical_rounding_and_frame_major_layout() {
    let t = Task {
        id: "rounding".into(),
        width: 2,
        height: 1,
        frames: 3,
        gates: vec![
            GateSpec::Linear {
                first: [0, 255, 100],
                last: [1, 254, 200],
            },
            GateSpec::Constant { rgb: [42; 3] },
        ],
    };
    assert_eq!(
        t.oracle().unwrap(),
        vec![
            [0, 255, 100],
            [42; 3],
            [1, 254, 150],
            [42; 3],
            [1, 254, 200],
            [42; 3]
        ]
    );
}

#[test]
fn speculation_requires_conventional_allowance_dependencies_and_strict_slack() {
    let e = Estimate {
        now_ns: 10,
        deadline_ns: 100,
        completion_ns: 40,
        verification_ns: 10,
        conventional_ns: 30,
        margin_ns: 9,
        dependencies_ready: true,
    };
    assert!(e.may_submit());
    assert!(!Estimate { margin_ns: 10, ..e }.may_submit());
    assert!(!Estimate {
        dependencies_ready: false,
        ..e
    }
    .may_submit());
    assert!(!Estimate { now_ns: 101, ..e }.may_submit());
    assert!(!Estimate {
        completion_ns: u64::MAX,
        ..e
    }
    .may_submit());
}
