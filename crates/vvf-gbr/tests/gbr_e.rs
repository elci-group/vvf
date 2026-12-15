use vvf_core::{Gate, GateKind, Limits, Rgb, Video};
use vvf_gbr::gbr_e;
use vvf_gbr::protocol::MAX_RESPONSE_BYTES;

fn video(frames: Vec<Vec<Rgb>>) -> Video {
    let width = frames.first().map(|frame| frame.len()).unwrap_or(0) as u32;
    Video {
        width,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn constant_video() -> Video {
    video(vec![vec![[4, 5, 6]], vec![[4, 5, 6]]])
}

fn proposal(source: &Video, gates: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "contract_version": 1,
        "block_id": "fixture",
        "width": source.width,
        "height": source.height,
        "frames": source.frames.len(),
        "timebase_num": source.timebase_num,
        "timebase_den": source.timebase_den,
        "source_commitment": gbr_e::commitment_hex(source),
        "schedules": [{ "gates": gates }],
    }))
    .unwrap()
}

fn screen(now_ns: u64, deadline_ns: u64) -> gbr_e::Screen<'static> {
    gbr_e::Screen {
        now_ns,
        deadline_ns,
        opportunity: None,
        cost: None,
        provider: None,
        footprint: None,
    }
}

fn footprint(source_bytes: u64, remote_bytes: Option<u64>) -> gbr_e::Footprint {
    gbr_e::Footprint {
        source_bytes: Some(source_bytes),
        candidate_bytes: Some(0),
        preparation_bytes: Some(0),
        response_bytes: Some(0),
        compilation_bytes: Some(0),
        verification_bytes: Some(0),
        concurrent_bytes: Some(0),
        child_bytes: Some(0),
        remote_bytes,
    }
}

#[test]
fn constant_programme_matches_the_planner_and_does_not_shrink_the_file() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let limits = Limits::default();
    let report = gbr_e::contest(&proposal, &source, &limits).unwrap();
    assert!(!report.smaller_file);
    assert_eq!(report.verdict, gbr_e::Verdict::Matched);
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(report.piecewise_file_bytes, report.deterministic_file_bytes);
    assert_eq!(
        report.best_deterministic_file_bytes,
        report.deterministic_file_bytes
    );
    assert!(report.generative_first_frame_ns <= report.generative_decode_ns);
    assert_eq!(
        report.generative_file_bytes,
        report.deterministic_file_bytes
    );
    assert_eq!(
        report.generative_programme_bytes,
        report.deterministic_programme_bytes
    );
    assert!(report.samples_bytes > 0);
}

#[test]
fn raw_restatement_of_a_constant_is_exact_and_not_smaller() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{
            "kind": "raw",
            "end": 2,
            "samples": [[4, 5, 6], [4, 5, 6]]
        }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let report = gbr_e::contest(&proposal, &source, &Limits::default()).unwrap();
    assert!(!report.smaller_file);
    assert!(report.generative_programme_bytes > report.deterministic_programme_bytes);
    assert_eq!(
        report.harvest,
        match report.verdict {
            gbr_e::Verdict::Matched => gbr_e::Harvest::SameFile,
            gbr_e::Verdict::LargerFile => gbr_e::Harvest::LargerFile,
            gbr_e::Verdict::SmallerFile => gbr_e::Harvest::SmallerFile,
        }
    );
    assert_ne!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_ne!(report.harvest, gbr_e::Harvest::SmallerFile);
}

#[test]
fn linear_gate_uses_the_decoder_interpolator() {
    let gate = Gate {
        start: 0,
        end: 4,
        reference: [0, 0, 0],
        kind: GateKind::Linear { end: [9, 0, 3] },
    };
    let source = video(
        (0..4)
            .map(|tick| vec![gate.sample(tick).unwrap()])
            .collect(),
    );
    let bytes = proposal(
        &source,
        serde_json::json!([{
            "kind": "linear",
            "end": 4,
            "first": [0, 0, 0],
            "last": [9, 0, 3]
        }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let report = gbr_e::contest(&proposal, &source, &Limits::default()).unwrap();
    assert!(!report.smaller_file);
    assert_eq!(
        report.generative_programme_bytes,
        report.deterministic_programme_bytes
    );
}

#[test]
fn structurally_valid_wrong_colour_fails_exactness() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let limits = Limits::default();
    assert!(gbr_e::compile(&proposal, &source, &limits).is_ok());
    let err = gbr_e::contest(&proposal, &source, &limits).unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
}

#[test]
fn commitment_explanation_copy_and_short_coverage_are_rejected() {
    let source = constant_video();
    let mut bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    );
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["source_commitment"] = serde_json::json!("ab".repeat(32));
    let wrong = serde_json::to_vec(&value).unwrap();
    assert!(gbr_e::parse(&wrong).is_ok());
    assert!(gbr_e::compile(&gbr_e::parse(&wrong).unwrap(), &source, &Limits::default()).is_err());

    value["source_commitment"] = serde_json::json!(gbr_e::commitment_hex(&source));
    value["explanation"] = serde_json::json!("because the field is flat");
    assert!(gbr_e::parse(&serde_json::to_vec(&value).unwrap()).is_err());

    bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "copy", "end": 2, "start": 0 }]),
    );
    assert!(gbr_e::parse(&bytes).is_err());

    bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 1, "rgb": [4, 5, 6] }]),
    );
    assert!(gbr_e::parse(&bytes).is_err());
}

#[test]
fn response_cap_matches_the_reconstruction_sandbox() {
    let oversized = vec![b' '; MAX_RESPONSE_BYTES + 1];
    assert!(gbr_e::parse(&oversized).is_err());
}

#[test]
fn shape_above_the_admission_side_is_rejected() {
    let value = serde_json::json!({
        "contract_version": 1,
        "block_id": "wide",
        "width": 1025,
        "height": 1,
        "frames": 1,
        "timebase_num": 1,
        "timebase_den": 24,
        "source_commitment": "ab".repeat(32),
        "schedules": [{ "gates": [{ "kind": "constant", "end": 1, "rgb": [0, 0, 0] }] }],
    });
    assert!(gbr_e::parse(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn piecewise_gate_decodes_through_the_canonical_sampler() {
    let gate = Gate {
        start: 0,
        end: 4,
        reference: [0, 0, 0],
        kind: GateKind::PiecewiseLinear {
            knots: vec![(0, [0, 0, 0]), (2, [8, 0, 0]), (3, [9, 1, 0])],
        },
    };
    let source = video(
        (0..4)
            .map(|tick| vec![gate.sample(tick).unwrap()])
            .collect(),
    );
    let bytes = proposal(
        &source,
        serde_json::json!([{
            "kind": "piecewise_linear",
            "end": 4,
            "knots": [
                {"offset": 0, "rgb": [0, 0, 0]},
                {"offset": 2, "rgb": [8, 0, 0]},
                {"offset": 3, "rgb": [9, 1, 0]}
            ]
        }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    assert!(gbr_e::contest(&proposal, &source, &Limits::default()).is_ok());
}

#[test]
fn late_candidate_is_not_compiled() {
    assert_eq!(gbr_e::arrival(4, 5), gbr_e::Arrival::InTime);
    assert_eq!(gbr_e::arrival(5, 5), gbr_e::Arrival::Late);
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let limits = Limits::default();
    assert!(gbr_e::contest_if_in_time(&proposal, &source, &limits, 5, 5)
        .unwrap()
        .is_none());
    let report = gbr_e::contest_if_in_time(&proposal, &source, &limits, 4, 5)
        .unwrap()
        .unwrap();
    assert_eq!(report.verdict, gbr_e::Verdict::Matched);
}

#[test]
fn deterministic_baseline_matches_the_contest_on_a_constant_block() {
    let source = constant_block(16, 16, 4, [2, 3, 4]);
    let limits = Limits::default();
    let measured = gbr_e::baseline(&source, &limits).unwrap();
    assert_eq!(measured.width, 16);
    assert_eq!(measured.frames, 4);
    assert_eq!(
        measured.source_commitment,
        measured.reconstruction_commitment
    );
    assert_eq!(measured.source_commitment, gbr_e::commitment(&source));
    assert!(measured.file_bytes > 0);
    assert!(measured.programme_bytes > 0);
    assert!(measured.samples_bytes > 0);
    assert!(measured.first_frame_ns <= measured.decode_ns);

    let gate = serde_json::json!({
        "kind": "constant",
        "end": 4,
        "rgb": [2, 3, 4]
    });
    let schedules = vec![serde_json::json!({ "gates": [gate] }); 16 * 16];
    let bytes = serde_json::to_vec(&serde_json::json!({
        "contract_version": 1,
        "block_id": "constant-16",
        "width": 16,
        "height": 16,
        "frames": 4,
        "timebase_num": 1,
        "timebase_den": 24,
        "source_commitment": gbr_e::commitment_hex(&source),
        "schedules": schedules,
    }))
    .unwrap();
    let report = gbr_e::contest(&gbr_e::parse(&bytes).unwrap(), &source, &limits).unwrap();
    assert_eq!(report.deterministic_file_bytes, measured.file_bytes);
    assert_eq!(report.verdict, gbr_e::Verdict::Matched);
    assert_eq!(
        gbr_e::opportunity(&measured),
        gbr_e::Opportunity::ProgrammeWithinSamples
    );
}

#[test]
fn deterministic_baseline_accepts_noise_and_rejects_an_oversized_side() {
    let source = noise_block(16, 16, 4);
    let measured = gbr_e::baseline(&source, &Limits::default()).unwrap();
    assert_eq!(
        measured.source_commitment,
        measured.reconstruction_commitment
    );
    assert!(measured.file_bytes > 0);
    match gbr_e::opportunity(&measured) {
        gbr_e::Opportunity::ProgrammeWithinSamples => {
            assert!(measured.programme_bytes <= measured.samples_bytes);
        }
        gbr_e::Opportunity::ProgrammeLostToSamples {
            file_bytes,
            programme_bytes,
            samples_bytes,
        } => {
            assert!(programme_bytes > samples_bytes);
            assert_eq!(file_bytes, measured.file_bytes);
            assert_eq!(programme_bytes, measured.programme_bytes);
            assert_eq!(samples_bytes, measured.samples_bytes);
            assert!(file_bytes <= samples_bytes);
        }
    }

    let wide = Video {
        width: 1025,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[0, 0, 0]; 1025]],
    };
    assert!(gbr_e::baseline(&wide, &Limits::default()).is_err());
}

#[test]
fn unknown_version_empty_identity_and_uppercase_digest_are_rejected() {
    let source = constant_video();
    let mut value: serde_json::Value = serde_json::from_slice(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    value["contract_version"] = serde_json::json!(2);
    assert!(gbr_e::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    value["contract_version"] = serde_json::json!(1);
    value["block_id"] = serde_json::json!("");
    assert!(gbr_e::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    value["block_id"] = serde_json::json!("fixture");
    value["source_commitment"] = serde_json::json!("AB".repeat(32));
    assert!(gbr_e::parse(&serde_json::to_vec(&value).unwrap()).is_err());
}

fn constant_block(width: u32, height: u32, frames: u32, rgb: Rgb) -> Video {
    let pixels = (width * height) as usize;
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![rgb; pixels]; frames as usize],
    }
}

fn noise_block(width: u32, height: u32, frames: u32) -> Video {
    let pixels = (width * height) as usize;
    let mut state = 0x1234_5678u32;
    let mut out = Vec::with_capacity(frames as usize);
    for _ in 0..frames {
        let mut frame = Vec::with_capacity(pixels);
        for _ in 0..pixels {
            frame.push([
                next_byte(&mut state),
                next_byte(&mut state),
                next_byte(&mut state),
            ]);
        }
        out.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: out,
    }
}

#[test]
fn governor_charges_one_call_and_refuses_a_repeat_or_a_late_candidate() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let limits = Limits::default();
    let mut governor = gbr_e::Governor::new(0);
    assert_eq!(
        governor.consider(&proposal, screen(0, 1), None),
        Err(gbr_e::Refusal::Budget)
    );
    assert!(governor
        .observe(&proposal, &source, &limits, screen(0, 1), None)
        .unwrap()
        .is_none());
    assert!(governor.notes().is_empty());

    let mut governor = gbr_e::Governor::new(1);
    assert_eq!(
        governor.consider(&proposal, screen(5, 5), None),
        Err(gbr_e::Refusal::Late)
    );
    assert!(governor
        .observe(&proposal, &source, &limits, screen(5, 5), None)
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 1);
    assert!(governor.notes().is_empty());

    let report = governor
        .observe(&proposal, &source, &limits, screen(4, 5), None)
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(governor.calls_remaining(), 0);
    assert_eq!(governor.notes().len(), 1);
    assert_eq!(
        governor.consider(&proposal, screen(4, 5), None),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
    assert!(governor
        .observe(&proposal, &source, &limits, screen(4, 5), None)
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 0);
    assert_eq!(governor.notes().len(), 1);
}

#[test]
fn governor_retains_an_inexact_contest_and_spends_the_call() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let mut governor = gbr_e::Governor::new(2);
    let err = governor
        .observe(&proposal, &source, &Limits::default(), screen(0, 1), None)
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(governor.notes().len(), 1);
    assert_eq!(governor.notes()[0].harvest, None);
    assert!(!governor.notes()[0].smaller_file);
    assert_eq!(
        governor.consider(&proposal, screen(0, 1), None),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert!(governor
        .observe(&proposal, &source, &Limits::default(), screen(0, 1), None)
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(governor.notes().len(), 1);
}

#[test]
fn governor_does_not_spend_a_call_when_samples_are_already_beaten() {
    let source = constant_block(16, 16, 4, [2, 3, 4]);
    let limits = Limits::default();
    let measured = gbr_e::baseline(&source, &limits).unwrap();
    let class = gbr_e::opportunity(&measured);
    assert_eq!(class, gbr_e::Opportunity::ProgrammeWithinSamples);
    let gate = serde_json::json!({
        "kind": "constant",
        "end": 4,
        "rgb": [2, 3, 4]
    });
    let schedules = vec![serde_json::json!({ "gates": [gate] }); 16 * 16];
    let bytes = serde_json::to_vec(&serde_json::json!({
        "contract_version": 1,
        "block_id": "constant-16",
        "width": 16,
        "height": 16,
        "frames": 4,
        "timebase_num": 1,
        "timebase_den": 24,
        "source_commitment": gbr_e::commitment_hex(&source),
        "schedules": schedules,
    }))
    .unwrap();
    let proposal = gbr_e::parse(&bytes).unwrap();
    let mut governor = gbr_e::Governor::new(1);
    assert_eq!(
        governor.consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(class),
                ..screen(0, 1)
            },
            None
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    assert!(governor
        .observe(
            &proposal,
            &source,
            &limits,
            gbr_e::Screen {
                opportunity: Some(class),
                ..screen(0, 1)
            },
            None
        )
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 1);
    assert!(governor.notes().is_empty());
    assert_eq!(
        governor.consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(class),
                ..screen(5, 5)
            },
            None
        ),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        gbr_e::Governor::new(0).consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(class),
                ..screen(0, 1)
            },
            None
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    let lost = gbr_e::Opportunity::ProgrammeLostToSamples {
        file_bytes: measured.file_bytes,
        programme_bytes: measured.samples_bytes + 1,
        samples_bytes: measured.samples_bytes,
    };
    assert_eq!(
        governor.consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(lost),
                ..screen(0, 1)
            },
            None
        ),
        Ok(())
    );
    assert_eq!(
        gbr_e::Governor::new(0).consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(lost),
                ..screen(0, 1)
            },
            None
        ),
        Err(gbr_e::Refusal::Budget)
    );
}

#[test]
fn governor_refuses_an_over_limit_quote_without_charging() {
    let source = constant_video();
    let bytes = proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    );
    let proposal = gbr_e::parse(&bytes).unwrap();
    let limits = Limits::default();
    let mut governor = gbr_e::Governor::new(2).with_purse(5, 8, 10);
    let over_call = gbr_e::Screen {
        cost: Some(6),
        ..screen(0, 1)
    };
    assert_eq!(
        governor.consider(&proposal, over_call, None),
        Err(gbr_e::Refusal::PerCall)
    );
    assert!(governor
        .observe(&proposal, &source, &limits, over_call, None)
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(governor.file_spent(), 0);
    assert_eq!(
        governor.consider(
            &proposal,
            gbr_e::Screen {
                cost: Some(6),
                ..screen(5, 5)
            },
            None
        ),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        gbr_e::Governor::new(0)
            .with_purse(5, 8, 10)
            .consider(&proposal, screen(0, 1), None),
        Err(gbr_e::Refusal::Unquoted)
    );
    assert_eq!(
        governor.consider(
            &proposal,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                cost: Some(6),
                ..screen(0, 1)
            },
            None
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );

    let quoted = gbr_e::Screen {
        cost: Some(5),
        ..screen(0, 1)
    };
    let report = governor
        .observe(&proposal, &source, &limits, quoted, None)
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(governor.file_spent(), 5);
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(
        governor.consider(&proposal, quoted, None),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
    assert_eq!(governor.file_spent(), 5);

    let open = gbr_e::Governor::new(1);
    assert_eq!(
        open.consider(
            &proposal,
            gbr_e::Screen {
                cost: Some(u64::MAX),
                ..screen(0, 1)
            },
            None
        ),
        Ok(())
    );
    assert_eq!(
        gbr_e::Governor::new(0)
            .with_purse(5, 8, 10)
            .consider(&proposal, quoted, None),
        Err(gbr_e::Refusal::Budget)
    );
}

#[test]
fn an_inexact_contest_keeps_its_quote() {
    let source = constant_video();
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut governor = gbr_e::Governor::new(3).with_purse(4, 6, 20);
    let quote = gbr_e::Screen {
        cost: Some(4),
        ..screen(0, 1)
    };
    let err = governor
        .observe(&inexact, &source, &Limits::default(), quote, None)
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    assert_eq!(governor.file_spent(), 4);
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(
        governor.consider(&inexact, quote, None),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert_eq!(governor.file_spent(), 4);

    let same_block = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    assert_eq!(
        governor.consider(&same_block, quote, None),
        Err(gbr_e::Refusal::PerBlock)
    );
    let other = video(vec![vec![[1, 2, 3]], vec![[1, 2, 3]]]);
    let other_block = gbr_e::parse(&proposal(
        &other,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [1, 2, 3] }]),
    ))
    .unwrap();
    assert_ne!(other_block.source_commitment, inexact.source_commitment);
    assert_eq!(governor.consider(&other_block, quote, None), Ok(()));

    let mut wider = gbr_e::Governor::new(2).with_purse(5, 10, 7);
    let first = gbr_e::Screen {
        cost: Some(4),
        ..screen(0, 1)
    };
    assert!(wider
        .observe(&inexact, &source, &Limits::default(), first, None)
        .is_err());
    let fresh = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 8] }]),
    ))
    .unwrap();
    assert_eq!(
        wider.consider(&inexact, first, None),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert_eq!(
        wider.consider(&fresh, first, None),
        Err(gbr_e::Refusal::PerFile)
    );
    assert_eq!(wider.calls_remaining(), 1);
    assert_eq!(wider.file_spent(), 4);

    let mut overflowing = gbr_e::Governor::new(2).with_purse(u64::MAX, u64::MAX, u64::MAX);
    assert!(overflowing
        .observe(
            &inexact,
            &source,
            &Limits::default(),
            gbr_e::Screen {
                cost: Some(1),
                ..screen(0, 1)
            },
            None
        )
        .is_err());
    let overflow = gbr_e::Screen {
        cost: Some(u64::MAX),
        ..screen(0, 1)
    };
    assert_eq!(
        overflowing.consider(&inexact, overflow, None),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert_eq!(
        overflowing.consider(&fresh, overflow, None),
        Err(gbr_e::Refusal::PerBlock)
    );
    assert_eq!(overflowing.file_spent(), 1);
}

#[test]
fn a_global_budget_stops_the_next_file_without_charging_it() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut treasury = gbr_e::Treasury::new(10);
    let mut first = gbr_e::Governor::new(2).with_purse(10, 10, 10);
    let four = gbr_e::Screen {
        cost: Some(4),
        ..screen(0, 1)
    };
    let err = first
        .observe(&inexact, &source, &limits, four, Some(&mut treasury))
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    assert_eq!(treasury.spent(), 4);
    assert_eq!(first.file_spent(), 4);

    let mut second = gbr_e::Governor::new(2).with_purse(10, 10, 10);
    let six = gbr_e::Screen {
        cost: Some(6),
        ..screen(0, 1)
    };
    let report = second
        .observe(&exact, &source, &limits, six, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(treasury.spent(), 10);
    assert_eq!(second.file_spent(), 6);
    assert_eq!(first.file_spent(), 4);

    let mut third = gbr_e::Governor::new(1).with_purse(10, 10, 10);
    let one = gbr_e::Screen {
        cost: Some(1),
        ..screen(0, 1)
    };
    assert_eq!(
        third.consider(&exact, one, Some(&treasury)),
        Err(gbr_e::Refusal::Global)
    );
    assert!(third
        .observe(&exact, &source, &limits, one, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(third.calls_remaining(), 1);
    assert_eq!(third.file_spent(), 0);
    assert_eq!(treasury.spent(), 10);
    assert_eq!(
        first.consider(&inexact, one, Some(&treasury)),
        Err(gbr_e::Refusal::Duplicate)
    );
    let other_colour = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 8] }]),
    ))
    .unwrap();
    assert_eq!(
        first.consider(&other_colour, one, Some(&treasury)),
        Err(gbr_e::Refusal::Global)
    );
    assert_eq!(first.file_spent(), 4);
}

#[test]
fn global_refusal_follows_the_file_ceiling_and_precedes_the_call_budget() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let treasury = gbr_e::Treasury::new(100);
    let tight = gbr_e::Governor::new(1).with_purse(10, 10, 3);
    let four = gbr_e::Screen {
        cost: Some(4),
        ..screen(0, 1)
    };
    assert_eq!(
        tight.consider(&exact, four, Some(&treasury)),
        Err(gbr_e::Refusal::PerFile)
    );
    assert_eq!(treasury.spent(), 0);

    let small = gbr_e::Treasury::new(4);
    let five = gbr_e::Screen {
        cost: Some(5),
        ..screen(0, 1)
    };
    assert_eq!(
        gbr_e::Governor::new(0).consider(&exact, five, Some(&small)),
        Err(gbr_e::Refusal::Global)
    );
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(5),
                ..screen(5, 5)
            },
            Some(&small),
        ),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        gbr_e::Governor::new(0).consider(&exact, screen(0, 1), Some(&small)),
        Err(gbr_e::Refusal::Unquoted)
    );
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                cost: Some(5),
                ..screen(0, 1)
            },
            Some(&small),
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    assert_eq!(small.spent(), 0);
    assert_eq!(small.limit(), 4);

    let mut global = gbr_e::Treasury::new(5);
    let mut open = gbr_e::Governor::new(1);
    let report = open
        .observe(&exact, &source, &limits, five, Some(&mut global))
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(open.file_spent(), 0);
    assert_eq!(global.spent(), 5);

    let mut wide = gbr_e::Treasury::new(u64::MAX);
    let mut governor = gbr_e::Governor::new(2);
    let err = governor
        .observe(
            &inexact,
            &source,
            &limits,
            gbr_e::Screen {
                cost: Some(1),
                ..screen(0, 1)
            },
            Some(&mut wide),
        )
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    assert_eq!(wide.spent(), 1);
    let other_colour = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 8] }]),
    ))
    .unwrap();
    assert_eq!(
        governor.consider(
            &inexact,
            gbr_e::Screen {
                cost: Some(u64::MAX),
                ..screen(0, 1)
            },
            Some(&wide),
        ),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert_eq!(
        governor.consider(
            &other_colour,
            gbr_e::Screen {
                cost: Some(u64::MAX),
                ..screen(0, 1)
            },
            Some(&wide),
        ),
        Err(gbr_e::Refusal::Global)
    );
    assert_eq!(wide.spent(), 1);
    assert_eq!(governor.calls_remaining(), 1);
}

#[test]
fn a_provider_ceiling_stops_that_provider_without_charging_it() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut treasury = gbr_e::Treasury::new(10);
    treasury.cap_provider("north", 3).unwrap();
    treasury.cap_provider("south", 3).unwrap();
    assert_eq!(
        treasury.cap_provider("north", 1).unwrap_err().to_string(),
        "invalid VVF: GBR-E provider"
    );
    assert_eq!(
        treasury.cap_provider("", 1).unwrap_err().to_string(),
        "invalid VVF: GBR-E provider"
    );
    assert_eq!(
        treasury.cap_provider("line\n", 1).unwrap_err().to_string(),
        "invalid VVF: GBR-E provider"
    );
    let mut governor = gbr_e::Governor::new(3).with_purse(10, 10, 10);
    let north = gbr_e::Screen {
        cost: Some(3),
        provider: Some("north"),
        ..screen(0, 1)
    };
    let err = governor
        .observe(&inexact, &source, &limits, north, Some(&mut treasury))
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    assert_eq!(treasury.spent(), 3);
    assert_eq!(treasury.provider_spent("north"), Some(3));
    assert_eq!(treasury.provider_spent("south"), Some(0));
    assert_eq!(treasury.provider_spent("east"), None);
    assert_eq!(governor.file_spent(), 3);
    let more = gbr_e::Screen {
        cost: Some(1),
        provider: Some("north"),
        ..screen(0, 1)
    };
    assert_eq!(
        governor.consider(&inexact, more, Some(&treasury)),
        Err(gbr_e::Refusal::Duplicate)
    );
    let other_colour = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 8] }]),
    ))
    .unwrap();
    assert_eq!(
        governor.consider(&other_colour, more, Some(&treasury)),
        Err(gbr_e::Refusal::Provider)
    );
    assert!(governor
        .observe(&inexact, &source, &limits, more, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(treasury.spent(), 3);
    assert_eq!(treasury.provider_spent("north"), Some(3));
    let south = gbr_e::Screen {
        cost: Some(3),
        provider: Some("south"),
        ..screen(0, 1)
    };
    let report = governor
        .observe(&exact, &source, &limits, south, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(treasury.spent(), 6);
    assert_eq!(treasury.provider_spent("south"), Some(3));
    assert_eq!(treasury.provider_spent("north"), Some(3));
    assert_eq!(
        governor.consider(
            &exact,
            gbr_e::Screen {
                cost: Some(1),
                provider: Some("east"),
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
    let other = gbr_e::Governor::new(1).with_purse(10, 10, 10);
    assert_eq!(
        other.consider(
            &exact,
            gbr_e::Screen {
                cost: Some(1),
                provider: Some("east"),
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::UnknownProvider)
    );
    assert_eq!(
        other.consider(
            &exact,
            gbr_e::Screen {
                cost: Some(1),
                provider: None,
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Unnamed)
    );
    assert_eq!(other.file_spent(), 0);
    assert_eq!(treasury.spent(), 6);
}

#[test]
fn provider_refusal_sits_between_the_file_ceiling_and_the_global_budget() {
    let source = constant_video();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let mut treasury = gbr_e::Treasury::new(100);
    treasury.cap_provider("north", 100).unwrap();
    let four = gbr_e::Screen {
        cost: Some(4),
        provider: Some("north"),
        ..screen(0, 1)
    };
    assert_eq!(
        gbr_e::Governor::new(1)
            .with_purse(10, 10, 3)
            .consider(&exact, four, Some(&treasury)),
        Err(gbr_e::Refusal::PerFile)
    );
    let mut tight = gbr_e::Treasury::new(100);
    tight.cap_provider("north", 2).unwrap();
    assert_eq!(
        gbr_e::Governor::new(1)
            .with_purse(10, 10, 10)
            .consider(&exact, four, Some(&tight)),
        Err(gbr_e::Refusal::Provider)
    );
    let mut global = gbr_e::Treasury::new(2);
    global.cap_provider("north", 100).unwrap();
    assert_eq!(
        gbr_e::Governor::new(1)
            .with_purse(10, 10, 10)
            .consider(&exact, four, Some(&global)),
        Err(gbr_e::Refusal::Global)
    );
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(4),
                provider: Some("north"),
                ..screen(5, 5)
            },
            Some(&tight),
        ),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        gbr_e::Governor::new(0).consider(&exact, screen(0, 1), Some(&tight)),
        Err(gbr_e::Refusal::Unquoted)
    );
    assert_eq!(
        gbr_e::Governor::new(0).consider(&exact, four, Some(&tight)),
        Err(gbr_e::Refusal::Provider)
    );
    assert_eq!(
        gbr_e::Governor::new(1).with_purse(5, 10, 10).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(9),
                provider: None,
                ..screen(0, 1)
            },
            Some(&tight),
        ),
        Err(gbr_e::Refusal::PerCall)
    );
    let open = gbr_e::Treasury::new(10);
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(4),
                provider: Some("north"),
                ..screen(0, 1)
            },
            Some(&open),
        ),
        Ok(())
    );
    assert_eq!(open.spent(), 0);
    assert_eq!(tight.spent(), 0);
    assert_eq!(global.spent(), 0);
}

#[test]
fn a_termination_threshold_closes_the_run_without_another_charge() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let mut closed = gbr_e::Treasury::new(5);
    closed.terminate_at(0).unwrap();
    assert!(closed.terminated());
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(1),
                ..screen(0, 1)
            },
            Some(&closed),
        ),
        Err(gbr_e::Refusal::Terminated)
    );
    assert_eq!(closed.spent(), 0);

    let mut treasury = gbr_e::Treasury::new(20);
    treasury.terminate_at(10).unwrap();
    assert_eq!(
        treasury.terminate_at(10).unwrap_err().to_string(),
        "invalid VVF: GBR-E termination"
    );
    assert_eq!(
        gbr_e::Treasury::new(20)
            .terminate_at(21)
            .unwrap_err()
            .to_string(),
        "invalid VVF: GBR-E termination"
    );
    let mut first = gbr_e::Governor::new(1).with_purse(10, 10, 20);
    let six = gbr_e::Screen {
        cost: Some(6),
        ..screen(0, 1)
    };
    let report = first
        .observe(&exact, &source, &limits, six, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(treasury.spent(), 6);
    assert!(!treasury.terminated());

    let mut second = gbr_e::Governor::new(1).with_purse(10, 10, 20);
    let four = gbr_e::Screen {
        cost: Some(4),
        ..screen(0, 1)
    };
    second
        .observe(&exact, &source, &limits, four, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(treasury.spent(), 10);
    assert!(treasury.terminated());

    let one = gbr_e::Screen {
        cost: Some(1),
        ..screen(0, 1)
    };
    let mut third = gbr_e::Governor::new(2).with_purse(10, 10, 20);
    assert_eq!(
        third.consider(&exact, one, Some(&treasury)),
        Err(gbr_e::Refusal::Terminated)
    );
    assert!(third
        .observe(&exact, &source, &limits, one, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(third.calls_remaining(), 2);
    assert_eq!(third.file_spent(), 0);
    assert_eq!(treasury.spent(), 10);
    assert_eq!(
        third.consider(
            &exact,
            gbr_e::Screen {
                cost: Some(0),
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Terminated)
    );
    assert_eq!(
        third.consider(&exact, screen(0, 1), Some(&treasury)),
        Err(gbr_e::Refusal::Terminated)
    );
    assert_eq!(
        third.consider(&exact, screen(5, 5), Some(&treasury)),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        third.consider(
            &exact,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                cost: Some(1),
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    assert_eq!(
        first.consider(&exact, one, Some(&treasury)),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
}

#[test]
fn a_quote_that_crosses_the_threshold_must_still_fit_the_ceiling() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let mut treasury = gbr_e::Treasury::new(10);
    treasury.terminate_at(10).unwrap();
    let eleven = gbr_e::Screen {
        cost: Some(11),
        ..screen(0, 1)
    };
    assert_eq!(
        gbr_e::Governor::new(1).consider(&exact, eleven, Some(&treasury)),
        Err(gbr_e::Refusal::Global)
    );
    assert!(!treasury.terminated());
    assert_eq!(treasury.spent(), 0);

    let mut capped = gbr_e::Treasury::new(20);
    capped.terminate_at(10).unwrap();
    capped.cap_provider("north", 3).unwrap();
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(4),
                provider: Some("north"),
                ..screen(0, 1)
            },
            Some(&capped),
        ),
        Err(gbr_e::Refusal::Provider)
    );
    assert_eq!(capped.spent(), 0);
    assert!(!capped.terminated());

    let full = gbr_e::Screen {
        cost: Some(10),
        ..screen(0, 1)
    };
    gbr_e::Governor::new(1)
        .observe(&exact, &source, &limits, full, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(treasury.spent(), 10);
    assert!(treasury.terminated());
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                cost: Some(1),
                ..screen(0, 1)
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Terminated)
    );

    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut marked = gbr_e::Treasury::new(20);
    let err = gbr_e::Governor::new(1)
        .observe(
            &inexact,
            &source,
            &limits,
            gbr_e::Screen {
                cost: Some(6),
                ..screen(0, 1)
            },
            Some(&mut marked),
        )
        .unwrap_err();
    assert_eq!(err.to_string(), "invalid VVF: GBR-E inexact");
    marked.terminate_at(5).unwrap();
    assert!(marked.terminated());
    assert_eq!(marked.spent(), 6);
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &inexact,
            gbr_e::Screen {
                cost: Some(1),
                ..screen(0, 1)
            },
            Some(&marked),
        ),
        Err(gbr_e::Refusal::Terminated)
    );
    assert_eq!(marked.spent(), 6);
}

fn claimed_smaller(best: usize, generative: usize) -> gbr_e::ContestReport {
    gbr_e::ContestReport {
        generative_file_bytes: generative,
        deterministic_file_bytes: best,
        piecewise_file_bytes: best,
        best_deterministic_file_bytes: best,
        generative_programme_bytes: 1,
        deterministic_programme_bytes: 1,
        samples_bytes: 1,
        generative_decode_ns: 5,
        deterministic_decode_ns: 8,
        generative_first_frame_ns: 1,
        verdict: gbr_e::Verdict::SmallerFile,
        harvest: gbr_e::Harvest::SmallerFile,
        smaller_file: true,
    }
}

#[test]
fn a_measured_constant_contest_is_not_a_discovery() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    assert_eq!(gbr_e::families(&exact), vec![gbr_e::Family::Constant]);
    let linear = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{
            "kind": "linear",
            "end": 2,
            "first": [4, 5, 6],
            "last": [7, 8, 9]
        }]),
    ))
    .unwrap();
    assert_eq!(gbr_e::families(&linear), vec![gbr_e::Family::Linear]);
    let mut governor = gbr_e::Governor::new(1);
    governor
        .observe(&exact, &source, &limits, screen(0, 1), None)
        .unwrap()
        .unwrap();
    assert!(governor.discoveries().is_empty());
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut failed = gbr_e::Governor::new(1);
    assert!(failed
        .observe(&inexact, &source, &limits, screen(0, 1), None)
        .is_err());
    assert!(failed.discoveries().is_empty());
}

#[test]
fn a_known_discovery_is_not_purchased_again() {
    let source = constant_video();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let linear = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{
            "kind": "linear",
            "end": 2,
            "first": [4, 5, 6],
            "last": [7, 8, 9]
        }]),
    ))
    .unwrap();
    let other = video(vec![vec![[1, 2, 3]], vec![[1, 2, 3]]]);
    let other_constant = gbr_e::parse(&proposal(
        &other,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [1, 2, 3] }]),
    ))
    .unwrap();
    let limits = Limits::default();
    let mut governor = gbr_e::Governor::new(2);
    let claimed = claimed_smaller(10, 7);
    let quote = gbr_e::Screen {
        cost: Some(3),
        provider: Some("north"),
        ..screen(0, 1)
    };
    assert!(!governor.remember(
        &exact,
        &gbr_e::ContestReport {
            harvest: gbr_e::Harvest::LargerFile,
            verdict: gbr_e::Verdict::LargerFile,
            smaller_file: false,
            ..claimed
        },
        quote,
    ));
    assert!(governor.discoveries().is_empty());
    assert!(!governor.remember(
        &exact,
        &gbr_e::ContestReport {
            generative_file_bytes: 10,
            best_deterministic_file_bytes: 10,
            ..claimed
        },
        quote,
    ));
    assert!(governor.remember(&exact, &claimed, quote));
    assert!(!governor.remember(&exact, &claimed, quote));
    let found = &governor.discoveries()[0];
    assert_eq!(found.families, vec![gbr_e::Family::Constant]);
    assert_eq!(found.gates, 1);
    assert_eq!(found.file_savings, 3);
    assert!(found.faster_decode);
    assert_eq!(found.provider.as_deref(), Some("north"));
    assert_eq!(found.model, None);
    assert_eq!(found.cost, Some(3));
    assert_eq!(found.source_commitment, exact.source_commitment);
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(
        governor.consider(&exact, quote, None),
        Err(gbr_e::Refusal::Known)
    );
    assert!(governor
        .observe(&exact, &source, &limits, quote, None)
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(governor.discoveries().len(), 1);
    assert_eq!(governor.consider(&linear, quote, None), Ok(()));
    assert_eq!(governor.consider(&other_constant, quote, None), Ok(()));
    assert_eq!(
        governor.consider(&exact, screen(5, 5), None),
        Err(gbr_e::Refusal::Late)
    );
    let mut closed = gbr_e::Treasury::new(5);
    closed.terminate_at(0).unwrap();
    assert_eq!(
        governor.consider(&exact, quote, Some(&closed)),
        Err(gbr_e::Refusal::Terminated)
    );
    assert_eq!(
        governor.consider(
            &exact,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                ..quote
            },
            None,
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    let mut emitted = gbr_e::Governor::new(1);
    emitted
        .observe(&exact, &source, &limits, screen(0, 1), None)
        .unwrap()
        .unwrap();
    assert!(emitted.remember(&exact, &claimed, quote));
    assert_eq!(
        emitted.consider(&exact, quote, None),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
}

#[test]
fn a_late_candidate_is_kept_without_a_charge_or_a_compile() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let linear = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{
            "kind": "linear",
            "end": 2,
            "first": [4, 5, 6],
            "last": [7, 8, 9]
        }]),
    ))
    .unwrap();
    let inexact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let mut treasury = gbr_e::Treasury::new(10);
    treasury.cap_provider("north", 10).unwrap();
    let mut governor = gbr_e::Governor::new(2).with_purse(5, 5, 5);
    let late = gbr_e::Screen {
        cost: Some(4),
        provider: Some("north"),
        ..screen(5, 5)
    };
    assert!(!governor.retain_late(&exact, screen(0, 1)));
    assert!(governor.late_records().is_empty());
    assert!(governor
        .observe(&inexact, &source, &limits, late, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(governor.file_spent(), 0);
    assert_eq!(treasury.spent(), 0);
    assert_eq!(treasury.provider_spent("north"), Some(0));
    assert!(governor.notes().is_empty());
    assert!(governor.discoveries().is_empty());
    assert_eq!(governor.late_records().len(), 1);
    let record = &governor.late_records()[0];
    assert_eq!(record.block_id, "fixture");
    assert_eq!(record.source_commitment, inexact.source_commitment);
    assert_eq!(record.families, vec![gbr_e::Family::Constant]);
    assert_eq!(record.now_ns, 5);
    assert_eq!(record.deadline_ns, 5);
    assert_eq!(record.provider.as_deref(), Some("north"));
    assert_eq!(record.cost, Some(4));
    assert!(!governor.retain_late(&inexact, gbr_e::Screen { now_ns: 9, ..late },));
    assert_eq!(governor.late_records()[0].now_ns, 5);
    assert_eq!(governor.late_records().len(), 1);
    assert!(governor
        .observe(&inexact, &source, &limits, late, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(treasury.spent(), 0);
    assert!(governor.retain_late(
        &inexact,
        gbr_e::Screen {
            now_ns: 9,
            deadline_ns: 8,
            ..late
        },
    ));
    assert!(governor.retain_late(&linear, late));
    let mut renamed = exact.clone();
    renamed.block_id = "other-block".to_string();
    assert!(governor.retain_late(&renamed, late));
    assert_eq!(governor.late_records().len(), 4);
    assert!(governor
        .observe(&exact, &source, &limits, screen(0, 1), Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.late_records().len(), 4);
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(treasury.spent(), 0);
    assert_eq!(
        governor.consider(&inexact, late, Some(&treasury)),
        Err(gbr_e::Refusal::Late)
    );

    let mut plain = gbr_e::Governor::new(1);
    plain
        .observe(&exact, &source, &limits, screen(0, 1), None)
        .unwrap()
        .unwrap();
    assert!(plain.late_records().is_empty());
    assert!(plain
        .observe(&exact, &source, &limits, screen(0, 1), None)
        .unwrap()
        .is_none());
    assert!(plain.late_records().is_empty());
    assert_eq!(plain.calls_remaining(), 0);
}

#[test]
fn piecewise_search_does_not_shrink_a_constant_block() {
    let source = constant_block(16, 16, 4, [2, 3, 4]);
    let control = gbr_e::piecewise_control(&source, &Limits::default()).unwrap();
    assert!(!control.smaller_file);
    assert_eq!(control.piecewise_file_bytes, control.baseline_file_bytes);
}

#[test]
fn piecewise_search_on_noise_reports_the_measured_files() {
    let source = noise_block(8, 8, 4);
    let control = gbr_e::piecewise_control(&source, &Limits::default()).unwrap();
    assert!(control.baseline_file_bytes > 0);
    assert!(control.piecewise_file_bytes > 0);
    assert_eq!(
        control.smaller_file,
        control.piecewise_file_bytes < control.baseline_file_bytes
    );
}

#[test]
fn opportunity_compares_programme_bytes_with_samples_bytes() {
    let mut measured = gbr_e::Baseline {
        width: 1,
        height: 1,
        frames: 1,
        source_commitment: [0; 32],
        reconstruction_commitment: [0; 32],
        file_bytes: 9,
        programme_bytes: 10,
        samples_bytes: 10,
        plan_ns: 0,
        encode_ns: 0,
        decode_ns: 0,
        first_frame_ns: 0,
    };
    assert_eq!(
        gbr_e::opportunity(&measured),
        gbr_e::Opportunity::ProgrammeWithinSamples
    );
    measured.programme_bytes = 12;
    measured.samples_bytes = 9;
    measured.file_bytes = 8;
    assert_eq!(
        gbr_e::opportunity(&measured),
        gbr_e::Opportunity::ProgrammeLostToSamples {
            file_bytes: 8,
            programme_bytes: 12,
            samples_bytes: 9,
        }
    );
}

#[test]
fn decode_savings_stay_off_the_host_books_unless_the_host_funds_them() {
    let mut terms = gbr_e::Lifecycle {
        storage_delta: 0,
        transmission_delta: 0,
        decode_delta: 10,
        deliveries: 1,
        generative_cost: 1,
        host_funds_decode: false,
    };
    let excluded = gbr_e::lifecycle(&terms).unwrap();
    assert_eq!(excluded.stated, 9);
    assert_eq!(excluded.host, -1);
    assert!(!excluded.viable);
    terms.host_funds_decode = true;
    let funded = gbr_e::lifecycle(&terms).unwrap();
    assert_eq!(funded.stated, 9);
    assert_eq!(funded.host, 9);
    assert!(funded.viable);

    terms.decode_delta = -20;
    terms.storage_delta = 10;
    terms.host_funds_decode = false;
    let user_penalty = gbr_e::lifecycle(&terms).unwrap();
    assert_eq!(user_penalty.stated, -11);
    assert_eq!(user_penalty.host, 9);
    assert!(user_penalty.viable);
    terms.host_funds_decode = true;
    let host_penalty = gbr_e::lifecycle(&terms).unwrap();
    assert_eq!(host_penalty.stated, -11);
    assert_eq!(host_penalty.host, -11);
    assert!(!host_penalty.viable);
}

#[test]
fn a_non_positive_host_benefit_is_not_viable() {
    let even = gbr_e::lifecycle(&gbr_e::Lifecycle {
        storage_delta: 4,
        transmission_delta: 0,
        decode_delta: 0,
        deliveries: 0,
        generative_cost: 4,
        host_funds_decode: false,
    })
    .unwrap();
    assert_eq!(even.stated, 0);
    assert_eq!(even.host, 0);
    assert!(!even.viable);
    let loss = gbr_e::lifecycle(&gbr_e::Lifecycle {
        storage_delta: -4,
        transmission_delta: 1,
        decode_delta: 100,
        deliveries: 2,
        generative_cost: 1,
        host_funds_decode: false,
    })
    .unwrap();
    assert_eq!(loss.host, -3);
    assert!(loss.stated > 0);
    assert!(!loss.viable);
}

#[test]
fn lifecycle_rejects_a_credit_and_an_unrepresentable_total() {
    let credit = gbr_e::lifecycle(&gbr_e::Lifecycle {
        storage_delta: 1,
        transmission_delta: 0,
        decode_delta: 0,
        deliveries: 0,
        generative_cost: -1,
        host_funds_decode: false,
    })
    .unwrap_err();
    assert_eq!(credit.to_string(), "invalid VVF: GBR-E generative cost");
    let wrapped = gbr_e::lifecycle(&gbr_e::Lifecycle {
        storage_delta: 0,
        transmission_delta: i64::MAX,
        decode_delta: i64::MAX,
        deliveries: u64::MAX,
        generative_cost: 0,
        host_funds_decode: true,
    })
    .unwrap_err();
    assert_eq!(wrapped.to_string(), "VVF resource limit: GBR-E lifecycle");
}

#[test]
fn structural_summary_counts_changes_and_is_not_exact_evidence() {
    let source = video(vec![vec![[1, 2, 3], [1, 2, 3]], vec![[1, 2, 3], [9, 2, 4]]]);
    let limits = Limits::default();
    let (structure, brief) = gbr_e::structural_brief(&source, &limits).unwrap();
    assert_eq!(brief.mode, gbr_e::InputMode::Structural);
    assert_eq!(brief.bytes, gbr_e::STRUCTURAL_BRIEF_BYTES);
    assert!(!brief.exact_evidence());
    assert_eq!(structure.width, 2);
    assert_eq!(structure.height, 1);
    assert_eq!(structure.frames, 2);
    assert_eq!(structure.channel_min, [1, 2, 3]);
    assert_eq!(structure.channel_max, [9, 2, 4]);
    assert_eq!(structure.temporal_changes, 1);
    assert_eq!(structure.max_temporal_step, 8);
    assert_eq!(structure.horizontal_changes, 1);
    let encoded = gbr_e::encode_structure(&structure);
    assert_eq!(encoded[0], 1);
    assert_eq!(u32::from_le_bytes(encoded[1..5].try_into().unwrap()), 2);
    assert_eq!(gbr_e::raw_brief(&source, &limits).unwrap().bytes, 12);
    assert!(brief.bytes > 12);

    let mut ragged = constant_block(2, 1, 1, [0, 0, 0]);
    ragged.frames[0].pop();
    assert_eq!(
        gbr_e::structural_brief(&ragged, &limits)
            .unwrap_err()
            .to_string(),
        "invalid VVF: source frame length"
    );
    let mut wide = constant_block(1, 1, 1, [0, 0, 0]);
    wide.width = 1025;
    assert_eq!(
        gbr_e::raw_brief(&wide, &limits).unwrap_err().to_string(),
        "invalid VVF: GBR-E shape"
    );
    let long = constant_block(1, 1, 17, [0, 0, 0]);
    assert_eq!(
        gbr_e::structural_brief(&long, &limits)
            .unwrap_err()
            .to_string(),
        "invalid VVF: GBR-E shape"
    );
}

#[test]
fn input_briefs_compare_size_and_do_not_request_inference() {
    let limits = Limits::default();
    let small = gbr_e::input_comparison(&constant_video(), &limits).unwrap();
    assert_eq!(small.raw.mode, gbr_e::InputMode::Raw);
    assert_eq!(small.raw.bytes, 6);
    assert_eq!(small.structural.bytes, gbr_e::STRUCTURAL_BRIEF_BYTES);
    assert_eq!(small.planner.mode, gbr_e::InputMode::Planner);
    assert_eq!(small.planner.bytes, gbr_e::PLANNER_BRIEF_BYTES);
    assert!(!small.structural_smaller_than_raw);
    assert!(!small.planner_smaller_than_raw);
    assert!(!small.raw.exact_evidence());
    assert!(!small.structural.exact_evidence());
    assert!(!small.planner.exact_evidence());
    assert_eq!(small.structure.channel_min, [4, 5, 6]);
    assert_eq!(small.structure.channel_max, [4, 5, 6]);
    assert_eq!(small.structure.temporal_changes, 0);
    assert_eq!(small.structure.horizontal_changes, 0);
    let lost =
        gbr_e::encode_planner(&gbr_e::baseline(&constant_video(), &limits).unwrap()).unwrap();
    assert_eq!(lost[0], 2);
    assert_eq!(lost[1], 1);

    let block = constant_block(16, 16, 4, [2, 3, 4]);
    let compared = gbr_e::input_comparison(&block, &limits).unwrap();
    assert_eq!(compared.raw.bytes, 16 * 16 * 4 * 3);
    assert!(compared.structural_smaller_than_raw);
    assert!(compared.planner_smaller_than_raw);
    assert!(!compared.structural.exact_evidence());
    assert_eq!(compared.structure.temporal_changes, 0);
    assert_eq!(compared.structure.horizontal_changes, 0);
    let within = gbr_e::encode_planner(&gbr_e::baseline(&block, &limits).unwrap()).unwrap();
    assert_eq!(within[1], 0);
    assert_eq!(
        within[26..58],
        gbr_e::baseline(&block, &limits).unwrap().source_commitment
    );
}

#[test]
fn the_same_proposal_is_not_purchased_twice() {
    let source = constant_video();
    let limits = Limits::default();
    let wrong = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let again = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    let other_colour = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 8] }]),
    ))
    .unwrap();
    let linear = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{
            "kind": "linear",
            "end": 2,
            "first": [4, 5, 6],
            "last": [7, 8, 9]
        }]),
    ))
    .unwrap();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    assert_eq!(gbr_e::fingerprint(&wrong), gbr_e::fingerprint(&again));
    assert_ne!(
        gbr_e::fingerprint(&wrong),
        gbr_e::fingerprint(&other_colour)
    );
    assert_ne!(gbr_e::fingerprint(&wrong), gbr_e::fingerprint(&linear));

    let mut treasury = gbr_e::Treasury::new(20);
    treasury.cap_provider("north", 20).unwrap();
    let mut governor = gbr_e::Governor::new(2).with_purse(5, 10, 20);
    let quote = gbr_e::Screen {
        cost: Some(4),
        provider: Some("north"),
        ..screen(0, 1)
    };
    assert!(governor
        .observe(&wrong, &source, &limits, quote, Some(&mut treasury))
        .is_err());
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(treasury.spent(), 4);
    assert_eq!(treasury.provider_spent("north"), Some(4));
    assert_eq!(governor.file_spent(), 4);
    assert_eq!(governor.notes().len(), 1);
    assert_eq!(governor.notes()[0].fingerprint, gbr_e::fingerprint(&wrong));
    assert!(governor.notes()[0].harvest.is_none());
    assert_eq!(
        governor.consider(&again, quote, Some(&treasury)),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert!(governor
        .observe(&again, &source, &limits, quote, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(treasury.spent(), 4);
    assert_eq!(governor.file_spent(), 4);
    assert_eq!(governor.notes().len(), 1);
    assert!(governor.discoveries().is_empty());
    assert!(governor.late_records().is_empty());

    let other = video(vec![vec![[1, 2, 3]], vec![[1, 2, 3]]]);
    let other_constant = gbr_e::parse(&proposal(
        &other,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [1, 2, 3] }]),
    ))
    .unwrap();
    assert_eq!(
        governor.consider(&other_constant, quote, Some(&treasury)),
        Ok(())
    );
    let mut renamed = wrong.clone();
    renamed.block_id = "other-block".to_string();
    assert_eq!(governor.consider(&renamed, quote, Some(&treasury)), Ok(()));
    assert!(gbr_e::Governor::new(1)
        .consider(&wrong, quote, None)
        .is_ok());

    assert!(governor
        .observe(&other_colour, &source, &limits, quote, Some(&mut treasury))
        .is_err());
    assert_eq!(governor.calls_remaining(), 0);
    assert_eq!(treasury.spent(), 8);
    assert_eq!(treasury.provider_spent("north"), Some(8));
    assert_eq!(governor.file_spent(), 8);
    assert_eq!(governor.notes().len(), 2);
    assert_ne!(
        governor.notes()[0].fingerprint,
        governor.notes()[1].fingerprint
    );

    assert_eq!(
        governor.consider(&wrong, screen(5, 5), Some(&treasury)),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        governor.consider(
            &wrong,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                ..quote
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    let mut closed = gbr_e::Treasury::new(5);
    closed.terminate_at(0).unwrap();
    assert_eq!(
        governor.consider(&wrong, quote, Some(&closed)),
        Err(gbr_e::Refusal::Terminated)
    );

    let mut family = gbr_e::Governor::new(1);
    assert!(family
        .observe(&linear, &source, &limits, screen(0, 1), None)
        .is_err());
    assert_eq!(
        family.consider(&linear, screen(0, 1), None),
        Err(gbr_e::Refusal::Duplicate)
    );
    assert!(family.remember(&linear, &claimed_smaller(10, 7), screen(0, 1)));
    assert_eq!(
        family.consider(&linear, screen(0, 1), None),
        Err(gbr_e::Refusal::Known)
    );
    assert_eq!(family.calls_remaining(), 0);

    let mut emitted = gbr_e::Governor::new(1);
    emitted
        .observe(&exact, &source, &limits, screen(0, 1), None)
        .unwrap()
        .unwrap();
    assert_eq!(
        emitted.consider(&exact, screen(0, 1), None),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );

    let mut held = gbr_e::Governor::new(1);
    assert!(held
        .observe(&wrong, &source, &limits, screen(5, 5), None)
        .unwrap()
        .is_none());
    assert!(held.notes().is_empty());
    assert_eq!(held.late_records().len(), 1);
    assert_eq!(held.consider(&wrong, screen(0, 1), None), Ok(()));
}

#[test]
fn a_memory_ceiling_refuses_a_gap_or_an_overage_without_charging() {
    let source = constant_video();
    let limits = Limits::default();
    let exact = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 6] }]),
    ))
    .unwrap();
    let wrong = gbr_e::parse(&proposal(
        &source,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [4, 5, 7] }]),
    ))
    .unwrap();
    assert_eq!(
        gbr_e::Governor::new(1).consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(u64::MAX, Some(9))),
                ..screen(0, 1)
            },
            None,
        ),
        Ok(())
    );

    let mut treasury = gbr_e::Treasury::new(10);
    treasury.cap_provider("north", 10).unwrap();
    let mut governor = gbr_e::Governor::new(2).with_purse(5, 5, 20).with_memory(8);
    let quote = gbr_e::Screen {
        cost: Some(4),
        provider: Some("north"),
        ..screen(0, 1)
    };
    assert_eq!(
        governor.consider(&exact, quote, Some(&treasury)),
        Err(gbr_e::Refusal::Unaccounted)
    );
    let mut partial = footprint(1, None);
    partial.compilation_bytes = None;
    assert_eq!(
        governor.consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(partial),
                ..quote
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Unaccounted)
    );
    let over = gbr_e::Screen {
        footprint: Some(footprint(9, Some(1000))),
        ..quote
    };
    assert_eq!(
        governor.consider(&wrong, over, Some(&treasury)),
        Err(gbr_e::Refusal::Memory)
    );
    assert!(governor
        .observe(&wrong, &source, &limits, over, Some(&mut treasury))
        .unwrap()
        .is_none());
    assert_eq!(governor.calls_remaining(), 2);
    assert_eq!(treasury.spent(), 0);
    assert_eq!(treasury.provider_spent("north"), Some(0));
    assert_eq!(governor.file_spent(), 0);
    assert!(governor.memory_uses().is_empty());
    let mut huge = footprint(0, None);
    huge.source_bytes = Some(u64::MAX);
    huge.candidate_bytes = Some(1);
    assert_eq!(
        governor.consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(huge),
                ..quote
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Memory)
    );

    let fit = gbr_e::Screen {
        footprint: Some(footprint(8, Some(1000))),
        ..quote
    };
    let report = governor
        .observe(&exact, &source, &limits, fit, Some(&mut treasury))
        .unwrap()
        .unwrap();
    assert_eq!(report.harvest, gbr_e::Harvest::AlreadyEmitted);
    assert_eq!(governor.calls_remaining(), 1);
    assert_eq!(treasury.spent(), 4);
    assert_eq!(governor.file_spent(), 4);
    assert_eq!(governor.memory_uses().len(), 1);
    assert_eq!(governor.memory_uses()[0].local_bytes, 8);
    assert_eq!(governor.memory_uses()[0].remote_bytes, Some(1000));
    assert_eq!(
        governor.consider(
            &wrong,
            gbr_e::Screen {
                now_ns: 5,
                deadline_ns: 5,
                footprint: Some(footprint(9, None)),
                ..quote
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::Late)
    );
    assert_eq!(
        governor.consider(&exact, over, Some(&treasury)),
        Err(gbr_e::Refusal::AlreadyEmitted)
    );
    let other = video(vec![vec![[1, 2, 3]], vec![[1, 2, 3]]]);
    let other_constant = gbr_e::parse(&proposal(
        &other,
        serde_json::json!([{ "kind": "constant", "end": 2, "rgb": [1, 2, 3] }]),
    ))
    .unwrap();
    assert_eq!(
        governor.consider(
            &other_constant,
            gbr_e::Screen {
                opportunity: Some(gbr_e::Opportunity::ProgrammeWithinSamples),
                footprint: Some(footprint(9, None)),
                ..quote
            },
            Some(&treasury),
        ),
        Err(gbr_e::Refusal::NoSizeGap)
    );
    let mut closed = gbr_e::Treasury::new(5);
    closed.terminate_at(0).unwrap();
    assert_eq!(
        governor.consider(&other_constant, over, Some(&closed)),
        Err(gbr_e::Refusal::Terminated)
    );

    let mut duplicated = gbr_e::Governor::new(2).with_memory(1);
    assert!(duplicated
        .observe(
            &wrong,
            &source,
            &limits,
            gbr_e::Screen {
                footprint: Some(footprint(1, None)),
                ..screen(0, 1)
            },
            None,
        )
        .is_err());
    assert_eq!(
        duplicated.consider(
            &wrong,
            gbr_e::Screen {
                footprint: Some(footprint(9, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Duplicate)
    );

    let both = gbr_e::Governor::new(1).with_purse(1, 1, 1).with_memory(4);
    assert_eq!(
        both.consider(
            &exact,
            gbr_e::Screen {
                cost: Some(3),
                footprint: Some(footprint(5, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Memory)
    );
    assert_eq!(
        both.consider(&exact, screen(0, 1), None),
        Err(gbr_e::Refusal::Unaccounted)
    );
    let broke = gbr_e::Governor::new(0).with_memory(4);
    assert_eq!(
        broke.consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(5, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Memory)
    );
    assert_eq!(
        gbr_e::Governor::new(1).with_memory(0).consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(0, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Ok(())
    );
    assert_eq!(
        gbr_e::Governor::new(1).with_memory(0).consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(1, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Memory)
    );

    let mut logged = gbr_e::Governor::new(1);
    assert!(logged
        .observe(
            &wrong,
            &source,
            &limits,
            gbr_e::Screen {
                footprint: Some(footprint(3, None)),
                ..screen(0, 1)
            },
            None,
        )
        .is_err());
    assert_eq!(logged.calls_remaining(), 0);
    assert_eq!(logged.memory_uses().len(), 1);
    assert_eq!(logged.memory_uses()[0].local_bytes, 3);
    assert_eq!(logged.memory_uses()[0].remote_bytes, None);
    let logged = logged.with_memory(1);
    assert_eq!(logged.memory_limit(), Some(1));
    assert_eq!(logged.memory_uses().len(), 1);
    assert_eq!(
        logged.consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(2, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Memory)
    );
    assert_eq!(
        logged.consider(
            &exact,
            gbr_e::Screen {
                footprint: Some(footprint(0, None)),
                ..screen(0, 1)
            },
            None,
        ),
        Err(gbr_e::Refusal::Budget)
    );
}

fn next_byte(state: &mut u32) -> u8 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*state >> 16) as u8
}
