//! Malformed and adversarial programmes (directive §19, gate G13): every
//! input is rejected cleanly or executes without panicking, within limits.

use proptest::prelude::*;
use vvf_weft::{cpu, reference, text, Error, Limits};

const MAX: usize = 1 << 26;

fn parse(src: &str) -> Result<vvf_weft::Valid, Error> {
    text::parse(src, &Limits::default())
}

fn rejected(src: &str) -> Error {
    parse(src).expect_err(src)
}

#[test]
fn coverage_must_be_exclusive_and_complete() {
    let ok = "weft 0.1\ndomain 2 1 4\nfill 0 0 2 1 0 4 u 1 2 3\n";
    assert!(parse(ok).is_ok());
    // Gap in time.
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 0 0 2 1 0 3 u 1 2 3\n"),
        Error::Invalid(_)
    ));
    // Missing pixel.
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 0 0 1 1 0 4 u 1 2 3\n"),
        Error::Invalid(_)
    ));
    // Overlapping writes.
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 0 0 2 1 0 4 u 1 2 3\nfill 1 0 1 1 2 3 u 0 0 0\n"),
        Error::Invalid(_)
    ));
    // Out of the domain.
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 0 0 3 1 0 4 u 1 2 3\n"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 0 0 2 1 0 5 u 1 2 3\n"),
        Error::Invalid(_)
    ));
    // Coordinate overflow.
    assert!(matches!(
        rejected("weft 0.1\ndomain 2 1 4\nfill 4294967295 0 2 1 0 4 u 1 2 3\n"),
        Error::Invalid(_)
    ));
}

#[test]
fn operation_shapes_are_checked() {
    // Ramp that would extrapolate past its denominator.
    rejected("weft 0.1\ndomain 1 1 4\nramp 0 0 1 1 0 4 2 u 0 0 0 u 9 9 9\n");
    rejected("weft 0.1\ndomain 1 1 4\nramp 0 0 1 1 0 4 0 u 0 0 0 u 9 9 9\n");
    // Piecewise topology.
    rejected("weft 0.1\ndomain 1 1 4\npiecewise 0 0 1 1 0 4 2 0 2 u 0 0 0 u 1 1 1\n");
    rejected("weft 0.1\ndomain 1 1 4\npiecewise 0 0 1 1 0 4 3 0 2 2 u 0 0 0 u 1 1 1 u 2 2 2\n");
    // Per-pixel payload of the wrong length.
    rejected("weft 0.1\ndomain 2 1 1\nfill 0 0 2 1 0 1 p 1 1 1\n");
    // Sample count.
    rejected("weft 0.1\ndomain 1 1 2\nsample 0 0 1 1 0 2 1 1 1\n");
    rejected("weft 0.1\ndomain 1 1 1\nsample 0 0 1 1 0 1 1 1 1 2 2 2\n");
    // Channel out of range; unknown instruction; version.
    rejected("weft 0.1\ndomain 1 1 1\nfill 0 0 1 1 0 1 u 256 0 0\n");
    rejected("weft 0.1\ndomain 1 1 1\njump 0 0 1 1 0 1\n");
    assert!(matches!(
        rejected("weft 9.9\ndomain 1 1 1\n"),
        Error::Invalid("unsupported WEFT-S version")
    ));
}

#[test]
fn resource_limits_bound_allocation() {
    // A sample declaration far larger than the payload budget fails before allocating.
    let huge = "weft 0.1\ndomain 8192 8192 65536\nsample 0 0 8192 8192 0 65536 1 2 3\n";
    assert!(matches!(rejected(huge), Error::Limit(_)));
    let limits = Limits {
        max_rwus: 1,
        ..Limits::default()
    };
    let two = "weft 0.1\ndomain 2 1 1\nfill 0 0 1 1 0 1 u 0 0 0\nfill 1 0 1 1 0 1 u 0 0 0\n";
    assert!(matches!(text::parse(two, &limits), Err(Error::Limit(_))));
    let limits = Limits {
        max_width: 4,
        ..Limits::default()
    };
    assert!(matches!(
        text::parse("weft 0.1\ndomain 5 1 1\n", &limits),
        Err(Error::Limit(_))
    ));
    // Executors honour the output bound.
    let valid = parse("weft 0.1\ndomain 64 64 64\nfill 0 0 64 64 0 64 u 1 1 1\n").unwrap();
    assert!(matches!(
        reference::execute(&valid, 0, 64, 1000),
        Err(Error::Limit(_))
    ));
    let plan = cpu::lower(valid);
    assert!(matches!(
        cpu::execute(&plan, 0, 64, 1000),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        cpu::execute(&plan, 3, 3, MAX),
        Err(Error::Invalid(_))
    ));
}

fn run_if_valid(src: &str) {
    if let Ok(valid) = text::parse(
        src,
        &Limits {
            max_payload_bytes: 1 << 20,
            ..Limits::default()
        },
    ) {
        let d = valid.domain();
        if d.pixels() * d.frames as usize <= 1 << 16 {
            let (b, _) = reference::execute(&valid, 0, d.frames, MAX).unwrap();
            let (c, _) = cpu::execute(&cpu::lower(valid), 0, d.frames, MAX).unwrap();
            assert_eq!(b, c);
        }
    }
}

const SEED: &str = "weft 0.1\ndomain 3 2 5\nfill 0 0 3 1 0 5 u 1 2 3\nramp 0 1 2 1 0 5 4 p 0 0 0 9 9 9 u 255 0 7\npiecewise 2 1 1 1 0 5 3 0 2 4 u 1 1 1 u 50 60 70 u 0 0 0\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]
    #[test]
    fn arbitrary_text_never_panics(s in "\\PC{0,200}") {
        run_if_valid(&s);
    }

    #[test]
    fn mutated_programmes_never_panic(edits in proptest::collection::vec((0usize..400, "[0-9 a-z]{0,3}"), 1..6)) {
        let mut s = SEED.to_string();
        for (at, insert) in edits {
            let at = at % (s.len() + 1);
            let at = (0..=at).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
            let cut = (at + insert.len()).min(s.len());
            let cut = (cut..=s.len()).find(|&i| s.is_char_boundary(i)).unwrap_or(s.len());
            s.replace_range(at..cut, &insert);
        }
        run_if_valid(&s);
    }
}

#[test]
fn seed_programme_is_valid_and_agrees() {
    assert!(parse(SEED).is_ok());
    run_if_valid(SEED);
}
