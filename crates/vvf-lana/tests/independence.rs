// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use vvf_lana::admit::Evidence;
use vvf_lana::bandwidth;
use vvf_lana::hypothetical::{self, project};
use vvf_lana::legology::{Budget, Offer};
use vvf_lana::orchestrator::{Orchestrator, Outcome};
use vvf_lana::returns::{FidelityContract, ReturnForm, TrustPolicy};
use vvf_lana::rev::{Membership, Participant};
use vvf_lana::schedule::{NativeCompletion, Reconstruction, Source};

fn pixels(block: u32, bytes: u64, saving: u64) -> Offer {
    Offer {
        block,
        form: ReturnForm::Pixels,
        payload_bytes: bytes,
        compute_saving: saving,
    }
}

fn evidence(form: ReturnForm, cost: u64) -> Evidence {
    Evidence {
        form,
        fidelity_ok: true,
        integrity_ok: true,
        before_deadline: true,
        resource_cost: cost,
    }
}

fn desktop() -> Participant {
    Participant {
        id: 1,
        membership: Membership::Participating,
        headroom_ppm: 800_000,
        min_headroom_ppm: 100_000,
        quota: 8,
        in_flight: 0,
    }
}

fn host(blocks: usize, devices: Vec<Participant>) -> Orchestrator {
    Orchestrator::new(
        &vec![Vec::new(); blocks],
        devices,
        FidelityContract::Exact,
        TrustPolicy::RefuseVerification,
        1_000,
    )
    .unwrap()
}

#[test]
fn admitted_lana_blocks_are_skipped_and_failure_leaves_the_forward_chain() {
    let mut host = host(8, vec![desktop()]);
    let budget = Budget {
        max_bytes: 100,
        min_saving_per_byte_ppm: 0,
    };
    let issued = host
        .issue(
            Source::Lana,
            &[pixels(7, 40, 80), pixels(6, 40, 80)],
            budget,
        )
        .unwrap();
    assert_eq!(
        issued.iter().map(|item| item.block).collect::<Vec<_>>(),
        vec![7, 6]
    );

    host.fail(7, Source::Lana, 1).unwrap();
    assert_eq!(
        host.deliver(6, Source::Lana, 1, evidence(ReturnForm::Pixels, 4))
            .unwrap(),
        Outcome::Reconstructed {
            block: 6,
            source: Source::Lana
        }
    );

    let mut reconstructed = Vec::new();
    while let Some(claim) = host.native_begin(Source::NativeCpu).unwrap() {
        reconstructed.push(claim.block);
        assert_eq!(
            host.native_complete(claim.block, Source::NativeCpu)
                .unwrap(),
            NativeCompletion::Admitted
        );
    }
    assert_eq!(reconstructed, vec![0, 1, 2, 3, 4, 5, 7]);
    assert!(host.frame_admitted());
    assert!(host.native_begin(Source::NativeGpu).unwrap().is_none());
}

#[test]
fn a_pending_offer_does_not_defer_native_reconstruction() {
    let mut host = host(4, vec![desktop()]);
    host.issue(
        Source::Lana,
        &[pixels(3, 10, 10)],
        Budget {
            max_bytes: 10,
            min_saving_per_byte_ppm: 0,
        },
    )
    .unwrap();
    let mut seen = Vec::new();
    while let Some(claim) = host.native_begin(Source::NativeCpu).unwrap() {
        seen.push((claim.block, claim.superseded_device));
        host.native_complete(claim.block, Source::NativeCpu)
            .unwrap();
    }
    assert_eq!(seen, vec![(0, None), (1, None), (2, None), (3, Some(1))]);
    assert_eq!(host.participant(1).unwrap().in_flight, 0);
    assert!(host.frame_admitted());
}

#[test]
fn the_first_published_reconstruction_wins() {
    let mut host = host(1, vec![desktop()]);
    host.issue(
        Source::Gbr,
        &[pixels(0, 8, 8)],
        Budget {
            max_bytes: 8,
            min_saving_per_byte_ppm: 0,
        },
    )
    .unwrap();
    let claim = host.native_begin(Source::NativeCpu).unwrap().unwrap();
    assert_eq!(claim.superseded_device, Some(1));
    assert_eq!(
        host.deliver(0, Source::Gbr, 1, evidence(ReturnForm::Pixels, 3))
            .unwrap(),
        Outcome::Reconstructed {
            block: 0,
            source: Source::Gbr
        }
    );
    assert_eq!(
        host.native_complete(0, Source::NativeCpu).unwrap(),
        NativeCompletion::Duplicate {
            winner: Source::Gbr
        }
    );
    assert_eq!(
        host.deliver(0, Source::Lana, 1, evidence(ReturnForm::Programme, 1))
            .unwrap(),
        Outcome::Duplicate {
            block: 0,
            winner: Some(Source::Gbr)
        }
    );
    assert_eq!(host.resource_remaining(), 997);
}

#[test]
fn verification_and_rejected_returns_leave_reconstruction_outstanding() {
    let mut host = Orchestrator::new(
        &[Vec::new()],
        vec![desktop()],
        FidelityContract::Exact,
        TrustPolicy::AllowVerification,
        50,
    )
    .unwrap();
    host.issue(
        Source::Lana,
        &[Offer {
            block: 0,
            form: ReturnForm::Verification,
            payload_bytes: 4,
            compute_saving: 4,
        }],
        Budget {
            max_bytes: 4,
            min_saving_per_byte_ppm: 0,
        },
    )
    .unwrap();
    assert_eq!(
        host.deliver(0, Source::Lana, 1, evidence(ReturnForm::Verification, 2))
            .unwrap(),
        Outcome::Verification { block: 0 }
    );
    assert!(host.verified(0).unwrap());
    assert_eq!(host.reconstruction(0).unwrap(), Reconstruction::Outstanding);
    assert!(!host.frame_admitted());

    let mut corrections = evidence(ReturnForm::Corrections, 1);
    assert_eq!(
        host.deliver(0, Source::Lana, 1, corrections).unwrap(),
        Outcome::Rejected {
            block: 0,
            reason: vvf_lana::admit::Reason::Form
        }
    );
    corrections.form = ReturnForm::Pixels;
    corrections.fidelity_ok = false;
    assert_eq!(
        host.deliver(0, Source::Lana, 1, corrections).unwrap(),
        Outcome::Rejected {
            block: 0,
            reason: vvf_lana::admit::Reason::Fidelity
        }
    );
    assert_eq!(host.reconstruction(0).unwrap(), Reconstruction::Outstanding);
    let claim = host.native_begin(Source::NativeCpu).unwrap().unwrap();
    host.native_complete(claim.block, Source::NativeCpu)
        .unwrap();
    assert!(host.frame_admitted());
}

#[test]
fn cancellation_and_missing_consent_do_not_stop_native_progress() {
    let mut waiting = desktop();
    waiting.membership = Membership::Discovered;
    let mut host = host(2, vec![waiting]);
    assert!(host
        .issue(
            Source::Lana,
            &[pixels(1, 5, 5)],
            Budget {
                max_bytes: 5,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap()
        .is_empty());
    host.authenticate(1).unwrap();
    assert!(host.consent(1).is_ok());
    let issued = host
        .issue(
            Source::Lana,
            &[pixels(1, 5, 5)],
            Budget {
                max_bytes: 5,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap();
    assert_eq!(issued.len(), 1);
    assert_eq!(host.cancel(1).unwrap(), 1);
    assert!(host.offer(1).unwrap().is_none());
    assert!(host
        .issue(
            Source::Lana,
            &[pixels(1, 5, 5)],
            Budget {
                max_bytes: 5,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap()
        .is_empty());
    assert!(host.native_begin(Source::NativeGpu).unwrap().is_some());
    host.native_complete(0, Source::NativeGpu).unwrap();
    host.native_begin(Source::NativeCpu).unwrap();
    host.native_complete(1, Source::NativeCpu).unwrap();
    assert!(host.frame_admitted());
}

#[test]
fn thermal_floor_stops_new_offers_and_a_finished_result_can_still_arrive() {
    let mut host = host(2, vec![desktop()]);
    host.issue(
        Source::Lana,
        &[pixels(1, 12, 24)],
        Budget {
            max_bytes: 12,
            min_saving_per_byte_ppm: 0,
        },
    )
    .unwrap();
    host.set_headroom(1, 0).unwrap();
    assert!(host
        .issue(
            Source::Lana,
            &[pixels(0, 12, 24)],
            Budget {
                max_bytes: 12,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap()
        .is_empty());
    assert_eq!(
        host.deliver(1, Source::Lana, 1, evidence(ReturnForm::Pixels, 6))
            .unwrap(),
        Outcome::Reconstructed {
            block: 1,
            source: Source::Lana
        }
    );
}

#[test]
fn legology_skips_an_expensive_far_block() {
    let mut host = host(4, vec![desktop()]);
    let issued = host
        .issue(
            Source::Lana,
            &[pixels(3, 10_000, 1), pixels(1, 100, 10_000)],
            Budget {
                max_bytes: 10_000,
                min_saving_per_byte_ppm: u64::from(vvf_lana::PPM),
            },
        )
        .unwrap();
    assert_eq!(issued.len(), 1);
    assert_eq!(issued[0].block, 1);
    assert_eq!(issued[0].form, ReturnForm::Pixels);
}

#[test]
fn dependencies_keep_reverse_offers_behind_admitted_predecessors() {
    let mut host = Orchestrator::new(
        &[Vec::new(), vec![0]],
        vec![desktop()],
        FidelityContract::Approximate { max_error: 2 },
        TrustPolicy::RefuseVerification,
        100,
    )
    .unwrap();
    let issued = host
        .issue(
            Source::Lana,
            &[pixels(0, 4, 4), pixels(1, 4, 4)],
            Budget {
                max_bytes: 8,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap();
    assert_eq!(issued.len(), 1);
    assert_eq!(issued[0].block, 0);
    host.deliver(0, Source::Lana, 1, evidence(ReturnForm::Pixels, 1))
        .unwrap();
    let next = host
        .issue(
            Source::Lana,
            &[Offer {
                block: 1,
                form: ReturnForm::Corrections,
                payload_bytes: 4,
                compute_saving: 4,
            }],
            Budget {
                max_bytes: 4,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap();
    assert_eq!(next[0].block, 1);
    assert_eq!(next[0].form, ReturnForm::Corrections);
    let mut corrective = evidence(ReturnForm::Corrections, 1);
    corrective.fidelity_ok = true;
    assert_eq!(
        host.deliver(1, Source::Lana, 1, corrective).unwrap(),
        Outcome::Reconstructed {
            block: 1,
            source: Source::Lana
        }
    );
    assert!(host.frame_admitted());
}

#[test]
fn production_crates_do_not_depend_on_lana() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for relative in [
        "Cargo.toml",
        "crates/vvf-decoder/Cargo.toml",
        "crates/vvf-execution/Cargo.toml",
        "apps/vvf-cli/Cargo.toml",
    ] {
        let text = std::fs::read_to_string(root.join(relative)).unwrap();
        assert!(
            !text.contains("vvf-lana"),
            "{relative} must not name vvf-lana"
        );
    }
}

#[test]
fn published_projection_and_bandwidth_table_stay_labelled_by_their_functions() {
    let projected = project(&hypothetical::illustrative_household()).unwrap();
    assert_eq!(projected.effective_milli_fps, 27_250);
    assert_eq!(projected.acceleration_hundredths, 273);
    let rates = bandwidth::uhd24_rgb8_return_rates().unwrap();
    assert_eq!(rates[0].published, bandwidth::PublishedRate::Megabits(239));
    assert_eq!(
        rates[4].published,
        bandwidth::PublishedRate::GigabitsHundredths(478)
    );
}
