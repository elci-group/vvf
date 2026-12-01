// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Integration tests for the Phase A SSP economic gate harness
//! (`vvf_verify::ssp_corpus`): the negative control must be rejected, all
//! gate numbers must come from real v13 coder byte counts, and every
//! admitted shot must save bytes.
use std::cmp::Ordering;
use vvf_core::Limits;
use vvf_verify::ssp_corpus::{
    corpus_candidates, gate_report, primed_bytes, shot_today, ssp_corpus, ssp_corpus_shots,
};
/// G-CONTROL on the harness itself: the negative control saves less than 1%
/// and admits nothing.
#[test]
fn gate_rejects_the_negative_control() {
    let report = gate_report("ssp-independent").unwrap();
    assert!(report.control);
    assert!(
        report.saving_bp < 100,
        "control saved {} bp: {:?}",
        report.saving_bp,
        report.saving_bp
    );
    assert!(report.rows.iter().all(|row| !row.admitted));
    assert!(report.gate_control);
    assert!(!report.gate_entry);
}

/// Admission decisions use real coder byte counts, not the Tier 0 estimates:
/// reversing the thumbnail-distance ordering of every shot's candidate list
/// must leave the byte-optimal foundation, the measured bytes, and the
/// admission decision unchanged.
#[test]
fn gate_numbers_come_from_the_real_coder_only() {
    let report = gate_report("ssp-broadcast").unwrap();
    let video = ssp_corpus("ssp-broadcast").unwrap();
    let candidates = corpus_candidates("ssp-broadcast").unwrap();
    let limits = Limits::default();
    for (s, &range) in ssp_corpus_shots("ssp-broadcast").iter().enumerate().skip(1) {
        let mut flipped = candidates[s].clone();
        flipped.sort_by(|a, b| {
            b.distance
                .total_cmp(&a.distance)
                .then(a.frame.cmp(&b.frame))
        });
        let mut best: Option<(usize, usize)> = None;
        for candidate in &flipped {
            let primed = primed_bytes(&video, candidate.frame, range, &limits).unwrap();
            let better = match best {
                None => true,
                Some((bytes, frame)) => match primed.cmp(&bytes) {
                    Ordering::Less => true,
                    Ordering::Greater => false,
                    Ordering::Equal => candidate.frame < frame,
                },
            };
            if better {
                best = Some((primed, candidate.frame));
            }
        }
        let (primed, foundation) = best.expect("candidates exist");
        let today = shot_today(&video, range, &limits).unwrap();
        let row = &report.rows[s];
        assert_eq!(row.primed_impl, Some(primed), "shot {s}");
        assert_eq!(row.foundation, Some(foundation), "shot {s}");
        assert_eq!(row.admitted, primed < today, "shot {s}");
        // And the row's bytes are exactly the measured delta.
        assert_eq!(
            primed_bytes(&video, foundation, range, &limits).unwrap(),
            primed
        );
    }
}

/// Every admitted shot on a positive corpus strictly undercuts today's keyed
/// encoding in real bytes.
#[test]
fn an_admitted_shot_saves_bytes_on_the_positive_corpus() {
    let report = gate_report("ssp-broadcast").unwrap();
    let admitted = report
        .rows
        .iter()
        .filter(|row| row.admitted)
        .collect::<Vec<_>>();
    assert!(!admitted.is_empty(), "a positive corpus admits something");
    for row in &admitted {
        assert!(row.primed_impl.unwrap() < row.today, "{row:?}");
        assert!(row.saving_bp.unwrap() > 0, "{row:?}");
    }
}
