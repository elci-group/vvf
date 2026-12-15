// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Run one queue until every block is admitted, and compare caller-supplied
//! savings with caller-supplied costs.
//!
//! Native CPU and GPU take a step on every round that still has canonical
//! work. External offers do not delay that step. The report uses the units
//! the caller put on each block. [`crate::reconstruct`] can fill those units
//! from a bounded canonical decode. It is not a timing, an energy figure, or
//! an admission of LANA into playback.

use crate::admit::Evidence;
use crate::legology::{Budget, Offer as ReturnOffer};
use crate::orchestrator::{Orchestrator, Outcome};
use crate::returns::ReturnForm;
use crate::schedule::{NativeCompletion, Source};
use crate::Error;

/// Which canonical lanes take forward steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeLane {
    Cpu,
    Gpu,
    Both,
}

/// Which external sources may receive reverse offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalPolicy {
    Lana,
    Gbr,
    Both,
}

/// What a participant does with an offer. The drive does not invent a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    /// Return `evidence` before the next native step.
    Deliver,
    /// Disconnect or decline. The block stays on the canonical chain.
    Fail,
    /// Keep the offer until the canonical chain reaches the block.
    Silent,
    /// The result arrives after the canonical chain has claimed the block
    /// and before that claim completes.
    AfterNativeClaim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quote {
    pub form: ReturnForm,
    pub payload_bytes: u64,
    pub compute_saving: u64,
    pub evidence: Evidence,
    pub response: Response,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPlan {
    /// Work the canonical chain records when it reconstructs the block.
    pub native_compute: u64,
    pub quotes: Vec<Quote>,
}

/// Converts payload bytes into the same work unit as `native_compute`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostModel {
    /// Millionths of a work unit charged per payload byte.
    pub work_per_payload_byte_ppm: u64,
    /// Millionths of a work unit charged per retained payload byte.
    pub retention_per_payload_byte_ppm: u64,
    pub orchestration_per_offer: u64,
    pub orchestration_per_decision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan<'a> {
    pub blocks: &'a [BlockPlan],
    pub budget: Budget,
    pub costs: &'a CostModel,
    pub lane: NativeLane,
    pub external: ExternalPolicy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub native_work: u64,
    pub avoided_work: u64,
    pub transfer_work: u64,
    pub verification_work: u64,
    pub retention_work: u64,
    pub orchestration_work: u64,
    pub duplicate_work: u64,
    pub cpu_blocks: u32,
    pub gpu_blocks: u32,
    pub lana_blocks: u32,
    pub gbr_blocks: u32,
    pub failed_offers: u32,
    pub rejected_returns: u32,
    pub frame_admitted: bool,
}

impl Report {
    pub fn overhead(self) -> Result<u64, Error> {
        [
            self.transfer_work,
            self.verification_work,
            self.retention_work,
            self.orchestration_work,
            self.duplicate_work,
        ]
        .into_iter()
        .try_fold(0u64, |sum, item| {
            sum.checked_add(item).ok_or(Error::Limit("LANA ledger"))
        })
    }

    /// Avoided work minus transfer, verification, retention, orchestration,
    /// and duplicate work. Zero is not a gain.
    pub fn net_saving(self) -> Result<i128, Error> {
        Ok(i128::from(self.avoided_work) - i128::from(self.overhead()?))
    }

    pub fn savings_exceed_cost(self) -> Result<bool, Error> {
        Ok(self.net_saving()? > 0)
    }
}

struct Active<'a> {
    host: &'a mut Orchestrator,
    blocks: &'a [BlockPlan],
    budget: Budget,
    costs: &'a CostModel,
    lane: NativeLane,
    external: ExternalPolicy,
    remaining: u64,
    exhausted: Vec<bool>,
    report: Report,
    gpu_turn: bool,
    lana_first: bool,
}

impl<'a> Active<'a> {
    fn run(&mut self) -> Result<Report, Error> {
        let rounds = u32::try_from(self.blocks.len())
            .unwrap_or(u32::MAX)
            .saturating_mul(4)
            .saturating_add(4);
        for _ in 0..rounds {
            if self.host.frame_admitted() {
                self.report.frame_admitted = true;
                return Ok(self.report);
            }
            let mut progress = self.offer_round()?;
            progress |= self.apply_ready()?;
            if self.host.frame_admitted() {
                self.report.frame_admitted = true;
                return Ok(self.report);
            }
            progress |= self.native_step()?;
            if !progress {
                return Err(Error::Limit("LANA drive made no progress"));
            }
        }
        Err(Error::Limit("LANA drive"))
    }

    fn offer_round(&mut self) -> Result<bool, Error> {
        let mut candidates = self.host.reverse_candidates();
        candidates.retain(|block| !self.exhausted[*block as usize]);
        let mut progress = false;
        let sources = self.source_pair();
        for (source, block) in sources.into_iter().zip(candidates) {
            progress |= self.issue_block(source, block)?;
        }
        Ok(progress)
    }

    fn source_pair(&mut self) -> [Source; 2] {
        match self.external {
            ExternalPolicy::Lana => [Source::Lana, Source::Lana],
            ExternalPolicy::Gbr => [Source::Gbr, Source::Gbr],
            ExternalPolicy::Both => {
                let pair = if self.lana_first {
                    [Source::Lana, Source::Gbr]
                } else {
                    [Source::Gbr, Source::Lana]
                };
                self.lana_first = !self.lana_first;
                pair
            }
        }
    }

    fn issue_block(&mut self, source: Source, block: u32) -> Result<bool, Error> {
        let quotes = &self.blocks[block as usize].quotes;
        let offers: Vec<ReturnOffer> = quotes
            .iter()
            .map(|quote| ReturnOffer {
                block,
                form: quote.form,
                payload_bytes: quote.payload_bytes,
                compute_saving: quote.compute_saving,
            })
            .collect();
        let budget = Budget {
            max_bytes: self.remaining,
            min_saving_per_byte_ppm: self.budget.min_saving_per_byte_ppm,
        };
        let issued = self.host.issue(source, &offers, budget)?;
        if issued.is_empty() {
            return Ok(false);
        }
        for item in &issued {
            self.remaining = self
                .remaining
                .checked_sub(item.payload_bytes)
                .ok_or(Error::Limit("LANA return budget"))?;
            self.add_orchestration(self.costs.orchestration_per_offer)?;
        }
        Ok(true)
    }

    fn apply_ready(&mut self) -> Result<bool, Error> {
        let mut progress = false;
        for index in 0..self.blocks.len() {
            let Some(offer) = self.host.offer(index as u32)? else {
                continue;
            };
            let quote = self.quote(index, offer.form)?;
            match quote.response {
                Response::Deliver => {
                    self.finish_delivery(index as u32, offer.source, offer.device, quote)?;
                    progress = true;
                }
                Response::Fail => {
                    self.host.fail(index as u32, offer.source, offer.device)?;
                    self.refund(quote.payload_bytes)?;
                    self.exhausted[index] = true;
                    self.report.failed_offers = self
                        .report
                        .failed_offers
                        .checked_add(1)
                        .ok_or(Error::Limit("LANA ledger"))?;
                    progress = true;
                }
                Response::Silent | Response::AfterNativeClaim => {}
            }
        }
        Ok(progress)
    }

    fn native_step(&mut self) -> Result<bool, Error> {
        let source = self.native_source();
        let pending = self.pending_offers()?;
        let Some(claim) = self.host.native_begin(source)? else {
            return Ok(false);
        };
        if let Some(offer) = pending.into_iter().find(|offer| offer.block == claim.block) {
            let quote = self.quote(claim.block as usize, offer.form)?;
            if quote.response == Response::AfterNativeClaim {
                self.finish_delivery(claim.block, offer.source, offer.device, quote)?;
            } else {
                self.refund(quote.payload_bytes)?;
            }
        }
        let native_compute = self.blocks[claim.block as usize].native_compute;
        match self.host.native_complete(claim.block, source)? {
            NativeCompletion::Admitted => {
                charge(&mut self.report.native_work, native_compute)?;
                self.count_native(source)?;
            }
            NativeCompletion::Duplicate { .. } => {
                charge(&mut self.report.duplicate_work, native_compute)?;
            }
        }
        self.exhausted[claim.block as usize] = true;
        Ok(true)
    }

    fn finish_delivery(
        &mut self,
        block: u32,
        source: Source,
        device: u16,
        quote: Quote,
    ) -> Result<(), Error> {
        let outcome = self.host.deliver(block, source, device, quote.evidence)?;
        self.account(quote, outcome)?;
        self.exhausted[block as usize] = true;
        Ok(())
    }

    fn account(&mut self, quote: Quote, outcome: Outcome) -> Result<(), Error> {
        charge(
            &mut self.report.transfer_work,
            scale(quote.payload_bytes, self.costs.work_per_payload_byte_ppm)?,
        )?;
        charge(
            &mut self.report.verification_work,
            quote.evidence.resource_cost,
        )?;
        self.add_orchestration(self.costs.orchestration_per_decision)?;
        match outcome {
            Outcome::Reconstructed { source, .. } => {
                charge(&mut self.report.avoided_work, quote.compute_saving)?;
                charge(
                    &mut self.report.retention_work,
                    scale(
                        quote.payload_bytes,
                        self.costs.retention_per_payload_byte_ppm,
                    )?,
                )?;
                self.count_external(source)?;
            }
            Outcome::Verification { .. } => {
                charge(
                    &mut self.report.retention_work,
                    scale(
                        quote.payload_bytes,
                        self.costs.retention_per_payload_byte_ppm,
                    )?,
                )?;
            }
            Outcome::Duplicate { .. } => {
                charge(&mut self.report.duplicate_work, quote.compute_saving)?;
            }
            Outcome::Rejected { .. } => {
                self.report.rejected_returns = self
                    .report
                    .rejected_returns
                    .checked_add(1)
                    .ok_or(Error::Limit("LANA ledger"))?;
            }
        }
        Ok(())
    }

    fn pending_offers(&self) -> Result<Vec<Pending>, Error> {
        let mut pending = Vec::new();
        for index in 0..self.blocks.len() {
            if let Some(offer) = self.host.offer(index as u32)? {
                pending.push(Pending {
                    block: index as u32,
                    source: offer.source,
                    device: offer.device,
                    form: offer.form,
                });
            }
        }
        Ok(pending)
    }

    fn quote(&self, index: usize, form: ReturnForm) -> Result<Quote, Error> {
        self.blocks
            .get(index)
            .and_then(|plan| plan.quotes.iter().find(|quote| quote.form == form))
            .copied()
            .ok_or(Error::Invalid("LANA return form"))
    }

    fn native_source(&mut self) -> Source {
        match self.lane {
            NativeLane::Cpu => Source::NativeCpu,
            NativeLane::Gpu => Source::NativeGpu,
            NativeLane::Both => {
                let source = if self.gpu_turn {
                    Source::NativeGpu
                } else {
                    Source::NativeCpu
                };
                self.gpu_turn = !self.gpu_turn;
                source
            }
        }
    }

    fn count_native(&mut self, source: Source) -> Result<(), Error> {
        let slot = match source {
            Source::NativeCpu => &mut self.report.cpu_blocks,
            Source::NativeGpu => &mut self.report.gpu_blocks,
            Source::Lana | Source::Gbr => return Err(Error::Invalid("LANA native source")),
        };
        *slot = slot.checked_add(1).ok_or(Error::Limit("LANA ledger"))?;
        Ok(())
    }

    fn count_external(&mut self, source: Source) -> Result<(), Error> {
        let slot = match source {
            Source::Lana => &mut self.report.lana_blocks,
            Source::Gbr => &mut self.report.gbr_blocks,
            Source::NativeCpu | Source::NativeGpu => {
                return Err(Error::Invalid("LANA external source"))
            }
        };
        *slot = slot.checked_add(1).ok_or(Error::Limit("LANA ledger"))?;
        Ok(())
    }

    fn add_orchestration(&mut self, amount: u64) -> Result<(), Error> {
        self.report.orchestration_work = self
            .report
            .orchestration_work
            .checked_add(amount)
            .ok_or(Error::Limit("LANA ledger"))?;
        Ok(())
    }

    fn refund(&mut self, bytes: u64) -> Result<(), Error> {
        self.remaining = self
            .remaining
            .checked_add(bytes)
            .ok_or(Error::Limit("LANA return budget"))?;
        Ok(())
    }
}

struct Pending {
    block: u32,
    source: Source,
    device: u16,
    form: ReturnForm,
}

fn charge(slot: &mut u64, amount: u64) -> Result<(), Error> {
    *slot = slot
        .checked_add(amount)
        .ok_or(Error::Limit("LANA ledger"))?;
    Ok(())
}

pub fn run(host: &mut Orchestrator, plan: Plan<'_>) -> Result<Report, Error> {
    if plan.blocks.len() != host.len() {
        return Err(Error::Invalid("LANA block plan"));
    }
    for plan_block in plan.blocks {
        for quote in &plan_block.quotes {
            if quote.payload_bytes == 0 || quote.compute_saving == 0 {
                return Err(Error::Invalid("LANA return payload"));
            }
            if quote.evidence.form != quote.form {
                return Err(Error::Invalid("LANA return form"));
            }
        }
    }
    Active {
        host,
        blocks: plan.blocks,
        budget: plan.budget,
        costs: plan.costs,
        lane: plan.lane,
        external: plan.external,
        remaining: plan.budget.max_bytes,
        exhausted: vec![false; plan.blocks.len()],
        report: Report::default(),
        gpu_turn: false,
        lana_first: true,
    }
    .run()
}

fn scale(bytes: u64, ppm: u64) -> Result<u64, Error> {
    let product = u128::from(bytes)
        .checked_mul(u128::from(ppm))
        .ok_or(Error::Limit("LANA ledger"))?;
    u64::try_from(product / u128::from(crate::PPM)).map_err(|_| Error::Limit("LANA ledger"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::returns::{FidelityContract, TrustPolicy};
    use crate::rev::{Membership, Participant};
    use crate::PPM;

    fn costs() -> CostModel {
        CostModel {
            work_per_payload_byte_ppm: u64::from(PPM),
            retention_per_payload_byte_ppm: u64::from(PPM),
            orchestration_per_offer: 1,
            orchestration_per_decision: 1,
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

    fn quote(response: Response) -> Quote {
        Quote {
            form: ReturnForm::Programme,
            payload_bytes: 10,
            compute_saving: 100,
            evidence: evidence(ReturnForm::Programme, 1),
            response,
        }
    }

    fn plans(count: usize, response: Response) -> Vec<BlockPlan> {
        (0..count)
            .map(|_| BlockPlan {
                native_compute: 100,
                quotes: vec![quote(response)],
            })
            .collect()
    }

    fn device(id: u16, quota: u32) -> Participant {
        Participant {
            id,
            membership: Membership::Participating,
            headroom_ppm: PPM,
            min_headroom_ppm: 0,
            quota,
            in_flight: 0,
        }
    }

    fn host(blocks: usize, devices: Vec<Participant>) -> Orchestrator {
        Orchestrator::new(
            &vec![Vec::new(); blocks],
            devices,
            FidelityContract::Exact,
            TrustPolicy::AllowVerification,
            10_000,
        )
        .unwrap()
    }

    fn execute(
        host: &mut Orchestrator,
        blocks: &[BlockPlan],
        external: ExternalPolicy,
        lane: NativeLane,
    ) -> Report {
        run(
            host,
            Plan {
                blocks,
                budget: Budget {
                    max_bytes: 1_000_000,
                    min_saving_per_byte_ppm: 0,
                },
                costs: &costs(),
                lane,
                external,
            },
        )
        .unwrap()
    }

    #[test]
    fn delivered_programmes_can_exceed_their_supplied_costs() {
        let plans = plans(4, Response::Deliver);
        let mut host = host(4, vec![device(1, 4)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Cpu);
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks + report.cpu_blocks, 4);
        assert!(report.lana_blocks >= 2);
        let admitted = u64::from(report.lana_blocks);
        assert_eq!(report.avoided_work, admitted * 100);
        assert_eq!(report.transfer_work, admitted * 10);
        assert_eq!(report.verification_work, admitted);
        assert_eq!(report.retention_work, admitted * 10);
        assert_eq!(report.orchestration_work, admitted * 2);
        assert_eq!(report.native_work, u64::from(report.cpu_blocks) * 100);
        assert!(report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_total_failure_still_finishes_on_the_canonical_chain() {
        let plans = plans(4, Response::Fail);
        let mut host = host(4, vec![device(1, 2)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Both);
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks, 0);
        assert_eq!(report.failed_offers, 3);
        assert_eq!(report.cpu_blocks + report.gpu_blocks, 4);
        assert_eq!(report.native_work, 400);
        assert_eq!(report.avoided_work, 0);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_late_result_that_loses_the_race_is_not_a_saving() {
        let plans = plans(1, Response::AfterNativeClaim);
        let mut host = host(1, vec![device(1, 1)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Cpu);
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks, 1);
        assert_eq!(report.cpu_blocks, 0);
        assert_eq!(report.duplicate_work, 100);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn verification_does_not_remove_native_reconstruction() {
        let mut sample = quote(Response::Deliver);
        sample.form = ReturnForm::Verification;
        sample.evidence.form = ReturnForm::Verification;
        sample.compute_saving = 100;
        let plans = vec![BlockPlan {
            native_compute: 100,
            quotes: vec![sample],
        }];
        let mut host = host(1, vec![device(1, 1)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Gpu);
        assert!(host.verified(0).unwrap());
        assert_eq!(report.gpu_blocks, 1);
        assert_eq!(report.lana_blocks, 0);
        assert_eq!(report.avoided_work, 0);
        assert_eq!(report.native_work, 100);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn no_participants_leaves_both_native_lanes_to_finish() {
        let plans = plans(3, Response::Deliver);
        let mut host = host(3, Vec::new());
        let report = execute(&mut host, &plans, ExternalPolicy::Both, NativeLane::Both);
        assert_eq!(report.cpu_blocks, 2);
        assert_eq!(report.gpu_blocks, 1);
        assert_eq!(report.lana_blocks + report.gbr_blocks, 0);
        assert_eq!(report.native_work, 300);
        assert_eq!(report.orchestration_work, 0);
    }

    #[test]
    fn lana_and_gbr_share_the_reverse_queue() {
        let plans = plans(2, Response::Deliver);
        let mut host = host(2, vec![device(1, 1), device(2, 1)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Both, NativeLane::Cpu);
        assert_eq!(report.lana_blocks, 1);
        assert_eq!(report.gbr_blocks, 1);
        assert_eq!(report.cpu_blocks, 0);
        assert!(report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn an_admitted_but_expensive_return_does_not_count_as_a_gain() {
        let mut sample = quote(Response::Deliver);
        sample.payload_bytes = 1_000;
        sample.compute_saving = 100;
        let plans = vec![BlockPlan {
            native_compute: 100,
            quotes: vec![sample],
        }];
        let mut host = host(1, vec![device(1, 1)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Gbr, NativeLane::Cpu);
        assert_eq!(report.gbr_blocks, 1);
        assert_eq!(report.transfer_work, 1_000);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn a_rejected_return_falls_back_to_native_reconstruction() {
        let mut sample = quote(Response::Deliver);
        sample.evidence.fidelity_ok = false;
        let plans = vec![BlockPlan {
            native_compute: 100,
            quotes: vec![sample],
        }];
        let mut host = host(1, vec![device(1, 1)]);
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Cpu);
        assert_eq!(report.rejected_returns, 1);
        assert_eq!(report.cpu_blocks, 1);
        assert_eq!(report.lana_blocks, 0);
        assert_eq!(report.native_work, 100);
        assert!(!report.savings_exceed_cost().unwrap());
    }

    #[test]
    fn dependencies_still_finish_when_only_the_frontier_can_be_offered() {
        let plans = plans(3, Response::Deliver);
        let mut host = Orchestrator::new(
            &[Vec::new(), vec![0], vec![1]],
            vec![device(1, 1)],
            FidelityContract::Exact,
            TrustPolicy::RefuseVerification,
            100,
        )
        .unwrap();
        let report = execute(&mut host, &plans, ExternalPolicy::Lana, NativeLane::Cpu);
        assert!(report.frame_admitted);
        assert_eq!(
            report.lana_blocks + report.cpu_blocks + report.gpu_blocks,
            3
        );
    }
}
