// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decode Qualification Manifest fields and the zero-failure bound.
//!
//! `-ln(0.05) / N` is the one-sided 95% rule-of-three factor. It is only
//! meaningful for trials that do not share a failure mechanism.

/// Upper bound on the failure probability of one independent trial after
/// zero observed failures. `confidence` is between 0 and 1.
pub fn upper_failure_bound(trials: u64, confidence: f64) -> f64 {
    if trials == 0 || !(0.0..1.0).contains(&confidence) {
        return f64::INFINITY;
    }
    let factor = -(1.0 - confidence).ln();
    factor / trials as f64
}

pub fn rule_of_three(trials: u64) -> f64 {
    upper_failure_bound(trials, 0.95)
}

#[derive(Clone, Debug)]
pub struct Manifest {
    pub specification: &'static str,
    pub encoder_revision: String,
    pub decoder_revision: String,
    pub bitstream_version: &'static str,
    pub execution_backend: &'static str,
    pub architecture: String,
    pub arithmetic_contract: &'static str,
    pub qualified_primitives: &'static str,
    pub corpus_digest: String,
    pub total_trials: u64,
    pub observed_failures: u64,
    pub fault_injection_passed: bool,
    pub bounded_fault_model_passed: bool,
    pub qualification_status: &'static str,
    pub tree_note: &'static str,
}

impl Manifest {
    pub fn pending(
        revision: &str,
        architecture: &str,
        corpus_digest: &str,
        trials: u64,
        failures: u64,
        bounded_faults_passed: bool,
    ) -> Self {
        Self {
            specification: "TDQB-1",
            encoder_revision: revision.to_string(),
            decoder_revision: revision.to_string(),
            bitstream_version: "scene wire versions accepted by parse_scene",
            execution_backend: "cpu-scalar",
            architecture: architecture.to_string(),
            arithmetic_contract: "integer-exact",
            qualified_primitives: "none; bounded evidence only",
            corpus_digest: corpus_digest.to_string(),
            total_trials: trials,
            observed_failures: failures,
            fault_injection_passed: false,
            bounded_fault_model_passed: bounded_faults_passed,
            qualification_status: "pending",
            tree_note: "Harness measurements describe the workspace that was compiled, including any uncommitted crate changes.",
        }
    }

    pub fn toml(&self) -> String {
        format!(
            "\
qualification:
  specification: {specification}
  encoder_revision: \"{encoder}\"
  decoder_revision: \"{decoder}\"
  bitstream_version: \"{bitstream}\"
  execution_backend: {backend}
  architecture: {architecture}
  arithmetic_contract: {arithmetic}
  qualified_primitives: []
  corpus_digest: \"{corpus}\"
  total_trials: {trials}
  observed_failures: {failures}
  fault_injection_passed: {faults}
  bounded_fault_model_passed: {bounded}
  qualification_status: {status}
  note: \"{note}\"
",
            specification = self.specification,
            encoder = self.encoder_revision,
            decoder = self.decoder_revision,
            bitstream = self.bitstream_version,
            backend = self.execution_backend,
            architecture = self.architecture,
            arithmetic = self.arithmetic_contract,
            corpus = self.corpus_digest,
            trials = self.total_trials,
            failures = self.observed_failures,
            faults = self.fault_injection_passed,
            bounded = self.bounded_fault_model_passed,
            status = self.qualification_status,
            note = self.tree_note,
        )
    }
}
