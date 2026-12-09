// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use vvf_tdqb::faults::{self, InjectedFault};
use vvf_tdqb::generate::{self, clip};
use vvf_tdqb::profiles::{self, AssuranceProfile};

#[test]
fn smoke_profiles_audit_clean_and_digests_match() {
    let spec = &generate::executed_subset()[3];
    let video = clip(spec.pattern, 4, 2, 4);
    let compiled = profiles::compile(&video).unwrap();
    for profile in AssuranceProfile::all() {
        let run = profiles::measure_compiled(*profile, &video, &compiled).unwrap();
        assert_eq!(run.audit_incorrect_samples, 0, "{}", profile.name());
        assert_eq!(run.audit_max_error, 0);
        assert!(run.digests_match);
    }
}

#[test]
fn trusted_t4_scar_is_zero_and_t1_is_not() {
    let faults = faults::inject_all().unwrap();
    assert!(faults
        .iter()
        .any(|fault| fault.executed && fault.affects_reconstruction));
    let t4 = faults::scar(&faults, "T4");
    let t1 = faults::scar(&faults, "T1");
    let t0 = faults::scar(&faults, "T0");
    let sidecar = faults::scar(&faults, "T4-sidecar");
    assert_eq!(t4.accepted_incorrect, 0, "{t4:?}");
    assert!(t4.affecting > 0);
    assert!(t1.accepted_incorrect > 0, "{}", describe(&faults));
    assert_eq!(t0.accepted_incorrect, 0);
    assert!(
        sidecar.accepted_incorrect > 0,
        "a replaced source digest must defeat T4"
    );
    let version = faults
        .iter()
        .find(|fault| fault.name == "incompatible_version")
        .unwrap();
    assert!(
        version.normative_error.to_lowercase().contains("version"),
        "{}",
        version.normative_error
    );
}

fn describe(faults: &[InjectedFault]) -> String {
    faults
        .iter()
        .map(|fault| {
            format!(
                "{} executed={} affects={} t1={} err={}",
                fault.name,
                fault.executed,
                fault.affects_reconstruction,
                fault.t1_accepts_incorrect,
                fault.normative_error
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}
