// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Independent admission. Evidence flags are produced by the local verifier.
//! A remote participant's own digest, confidence, or completion notice is not
//! evidence. Rejecting a result does not create a native obligation and does
//! not remove one.

use crate::returns::{FidelityContract, ReturnForm, TrustPolicy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub form: ReturnForm,
    pub fidelity_ok: bool,
    pub integrity_ok: bool,
    pub before_deadline: bool,
    pub resource_cost: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    pub contract: FidelityContract,
    pub trust: TrustPolicy,
    pub resource_remaining: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Form,
    Trust,
    Fidelity,
    Integrity,
    Deadline,
    Resource,
    MismatchedOffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Admit,
    Reject(Reason),
}

pub fn decide(evidence: &Evidence, gate: &Gate) -> Decision {
    if let Some(reason) = form_reason(evidence.form, gate) {
        return Decision::Reject(reason);
    }
    if !evidence.fidelity_ok {
        return Decision::Reject(Reason::Fidelity);
    }
    if !evidence.integrity_ok {
        return Decision::Reject(Reason::Integrity);
    }
    if !evidence.before_deadline {
        return Decision::Reject(Reason::Deadline);
    }
    if evidence.resource_cost > gate.resource_remaining {
        return Decision::Reject(Reason::Resource);
    }
    Decision::Admit
}

fn form_reason(form: ReturnForm, gate: &Gate) -> Option<Reason> {
    if matches!(form, ReturnForm::Corrections) && matches!(gate.contract, FidelityContract::Exact) {
        return Some(Reason::Form);
    }
    if matches!(form, ReturnForm::Verification)
        && matches!(gate.trust, TrustPolicy::RefuseVerification)
    {
        return Some(Reason::Trust);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(form: ReturnForm) -> Evidence {
        Evidence {
            form,
            fidelity_ok: true,
            integrity_ok: true,
            before_deadline: true,
            resource_cost: 1,
        }
    }

    fn gate() -> Gate {
        Gate {
            contract: FidelityContract::Exact,
            trust: TrustPolicy::RefuseVerification,
            resource_remaining: 10,
        }
    }

    #[test]
    fn exact_contract_rejects_corrections_and_untrusted_verification() {
        assert_eq!(
            decide(&evidence(ReturnForm::Corrections), &gate()),
            Decision::Reject(Reason::Form)
        );
        assert_eq!(
            decide(&evidence(ReturnForm::Verification), &gate()),
            Decision::Reject(Reason::Trust)
        );
        assert_eq!(
            decide(&evidence(ReturnForm::Programme), &gate()),
            Decision::Admit
        );
    }

    #[test]
    fn failed_checks_reject_without_depending_on_later_fields() {
        let mut sample = evidence(ReturnForm::Pixels);
        sample.fidelity_ok = false;
        sample.before_deadline = false;
        assert_eq!(decide(&sample, &gate()), Decision::Reject(Reason::Fidelity));
        sample.fidelity_ok = true;
        sample.integrity_ok = false;
        assert_eq!(
            decide(&sample, &gate()),
            Decision::Reject(Reason::Integrity)
        );
        sample.integrity_ok = true;
        assert_eq!(decide(&sample, &gate()), Decision::Reject(Reason::Deadline));
        sample.before_deadline = true;
        sample.resource_cost = 11;
        assert_eq!(decide(&sample, &gate()), Decision::Reject(Reason::Resource));
    }
}
