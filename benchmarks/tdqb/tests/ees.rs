//! EES-01 candidate identity. Times are not locked.

use vvf_tdqb::ees;

struct Expect {
    name: &'static str,
    frames: u32,
    native: u64,
    native_wire: u16,
    programme: u64,
    samples: u64,
    kept: u64,
    /// Field-only programme length. `None` is not used; the field file is always present here.
    field: u64,
    /// Gate-sparse re-plan length. `None` means the 64-frame skip.
    replan_bytes: Option<u64>,
}

fn contest_expects() -> Vec<Expect> {
    vec![
        Expect {
            name: "moving",
            frames: 32,
            native: 3168,
            native_wire: 3,
            programme: 305,
            samples: 1483,
            kept: 305,
            field: 305,
            replan_bytes: Some(708),
        },
        Expect {
            name: "exceptions",
            frames: 32,
            native: 4156,
            native_wire: 4,
            programme: 470,
            samples: 467,
            kept: 467,
            field: 470,
            replan_bytes: Some(470),
        },
        Expect {
            name: "exposure",
            frames: 32,
            native: 3472,
            native_wire: 5,
            programme: 2051,
            samples: 2007,
            kept: 2007,
            field: 2051,
            replan_bytes: Some(2051),
        },
        Expect {
            name: "regional-exposure",
            frames: 32,
            native: 3816,
            native_wire: 16,
            programme: 2310,
            samples: 2323,
            kept: 2310,
            field: 2310,
            replan_bytes: Some(2310),
        },
        Expect {
            name: "sprite-24x8x12-e4",
            frames: 12,
            native: 2741,
            native_wire: 6,
            programme: 309,
            samples: 657,
            kept: 309,
            field: 309,
            replan_bytes: Some(401),
        },
        Expect {
            name: "sprite-32x12x16-e6",
            frames: 16,
            native: 5353,
            native_wire: 6,
            programme: 415,
            samples: 979,
            kept: 415,
            field: 415,
            replan_bytes: Some(590),
        },
        Expect {
            name: "sprite-40x16x20-e8",
            frames: 20,
            native: 8829,
            native_wire: 6,
            programme: 517,
            samples: 1367,
            kept: 517,
            field: 517,
            replan_bytes: Some(782),
        },
        Expect {
            name: "sprite-48x16x24-e10",
            frames: 24,
            native: 10669,
            native_wire: 6,
            programme: 592,
            samples: 1687,
            kept: 592,
            field: 592,
            replan_bytes: Some(928),
        },
        Expect {
            name: "sprite-67x8x64-e4",
            frames: 64,
            native: 7629,
            native_wire: 6,
            programme: 647,
            samples: 2142,
            kept: 647,
            field: 647,
            replan_bytes: None,
        },
        Expect {
            name: "sprite-48x16x24-e10-frozen",
            frames: 24,
            native: 12948,
            native_wire: 2,
            programme: 3502,
            samples: 5787,
            kept: 3502,
            field: 3502,
            replan_bytes: Some(4706),
        },
        Expect {
            name: "sprite-67x8x64-e4-frozen",
            frames: 64,
            native: 9220,
            native_wire: 2,
            programme: 3319,
            samples: 6418,
            kept: 3319,
            field: 3319,
            replan_bytes: None,
        },
        Expect {
            name: "sprite-67x8x64-e4-flicker",
            frames: 64,
            native: 113668,
            native_wire: 1,
            programme: 45775,
            samples: 48677,
            kept: 45775,
            field: 45775,
            replan_bytes: None,
        },
    ]
}

#[test]
fn ees_splits_the_field_programme_from_the_replan() {
    let report = ees::probe(1).expect("ees probe");
    let expects = contest_expects();
    assert_eq!(report.clips.len(), expects.len());
    for (clip, expect) in report.clips.iter().zip(expects) {
        assert_eq!(clip.name, expect.name);
        assert_eq!(clip.frames, expect.frames);
        assert_eq!(clip.repeats, 1);
        let native = candidate(clip, "native");
        let field = candidate(clip, "v13-f");
        let replan = candidate(clip, "v13-r");
        let samples = candidate(clip, "v13-s");
        let winner = candidate(clip, "v13-w");
        assert!(native.available && native.incorrect == 0);
        assert_eq!(native.bytes, expect.native);
        assert_eq!(native.wire, expect.native_wire);
        assert!(field.available && field.incorrect == 0 && field.wire == 13);
        assert_eq!(field.bytes, expect.field, "{}", clip.name);
        assert!(samples.available && samples.incorrect == 0);
        assert_eq!(samples.bytes, expect.samples);
        assert_eq!(samples.wire, 13);
        assert!(winner.available && winner.incorrect == 0);
        assert_eq!(winner.bytes, expect.kept);
        match expect.replan_bytes {
            Some(bytes) => {
                assert!(replan.available, "{}", clip.name);
                assert_eq!(replan.wire, 13);
                assert_eq!(replan.incorrect, 0);
                assert_eq!(replan.bytes, bytes, "{}", clip.name);
                assert_eq!(field.bytes.min(replan.bytes), expect.programme);
            }
            None => {
                assert!(!replan.available, "{}", clip.name);
                assert!(replan.reason.contains("64"));
                assert_eq!(field.bytes, expect.programme, "{}", clip.name);
            }
        }
    }
}

#[test]
fn ees_warm_reuse_keeps_the_same_files_and_stays_exact() {
    let report = ees::probe_warm(1).expect("warm probe");
    let expects = contest_expects();
    assert_eq!(report.clips.len(), expects.len());
    for (clip, expect) in report.clips.iter().zip(expects) {
        assert_eq!(clip.name, expect.name);
        assert_eq!(clip.frames, expect.frames);
        assert_eq!(clip.repeats, 1);
        let native = warm(clip, "native");
        let field = warm(clip, "v13-f");
        let replan = warm(clip, "v13-r");
        let samples = warm(clip, "v13-s");
        let winner = warm(clip, "v13-w");
        assert!(native.available && native.incorrect_first == 0 && native.incorrect_retained == 0);
        assert!(native.warm_ns > 0 && native.first_execute_ns > 0);
        assert_eq!(native.bytes, expect.native);
        assert_eq!(native.wire, expect.native_wire);
        assert!(field.available && field.incorrect_first == 0 && field.incorrect_retained == 0);
        assert_eq!(field.wire, 13);
        assert_eq!(field.bytes, expect.field, "{}", clip.name);
        assert!(field.warm_ns > 0);
        assert!(samples.available && samples.incorrect_retained == 0);
        assert_eq!(samples.bytes, expect.samples);
        assert_eq!(samples.wire, 13);
        assert!(winner.available && winner.incorrect_retained == 0);
        assert_eq!(winner.bytes, expect.kept);
        match expect.replan_bytes {
            Some(bytes) => {
                assert!(replan.available, "{}", clip.name);
                assert_eq!(replan.wire, 13);
                assert_eq!(replan.incorrect_retained, 0);
                assert_eq!(replan.bytes, bytes, "{}", clip.name);
                assert_eq!(field.bytes.min(replan.bytes), expect.programme);
            }
            None => {
                assert!(!replan.available, "{}", clip.name);
                assert!(replan.reason.contains("64"));
                assert_eq!(field.bytes, expect.programme, "{}", clip.name);
            }
        }
    }
}

fn candidate<'a>(clip: &'a ees::Clip, id: &str) -> &'a ees::Candidate {
    clip.candidates
        .iter()
        .find(|candidate| candidate.id == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

fn warm<'a>(clip: &'a ees::WarmClip, id: &str) -> &'a ees::WarmCandidate {
    clip.candidates
        .iter()
        .find(|candidate| candidate.id == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}
