// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Host-facing coordinator for one reconstruction queue.
//!
//! Native progress never consults device membership, offers, or deadlines.
//! External delivery is applied only after [`crate::admit`] accepts locally
//! produced evidence. LANA-V records verification and leaves the block open.

use crate::admit::{self, Decision, Evidence, Gate, Reason};
use crate::legology::{self, Budget, Offer as ReturnOffer};
use crate::returns::{FidelityContract, ReturnForm, TrustPolicy};
use crate::rev::{self, Membership, Participant};
use crate::schedule::{
    NativeClaim, NativeCompletion, Offer, Publish, Queue, Reconstruction, Source,
};
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issued {
    pub block: u32,
    pub device: u16,
    pub source: Source,
    pub form: ReturnForm,
    pub payload_bytes: u64,
    pub compute_saving: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Reconstructed { block: u32, source: Source },
    Verification { block: u32 },
    Duplicate { block: u32, winner: Option<Source> },
    Rejected { block: u32, reason: Reason },
}

pub struct Orchestrator {
    queue: Queue,
    devices: Vec<Participant>,
    contract: FidelityContract,
    trust: TrustPolicy,
    resource_remaining: u64,
}

impl Orchestrator {
    pub fn new(
        predecessors: &[Vec<u32>],
        devices: Vec<Participant>,
        contract: FidelityContract,
        trust: TrustPolicy,
        resource_budget: u64,
    ) -> Result<Self, Error> {
        rev::validate(&devices)?;
        Ok(Self {
            queue: Queue::new(predecessors)?,
            devices,
            contract,
            trust,
            resource_remaining: resource_budget,
        })
    }

    pub fn resource_remaining(&self) -> u64 {
        self.resource_remaining
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn frame_admitted(&self) -> bool {
        self.queue.frame_admitted()
    }

    /// Blocks that can be offered, furthest first.
    pub fn reverse_candidates(&self) -> Vec<u32> {
        self.queue.reverse_candidates()
    }

    pub fn reconstruction(&self, block: u32) -> Result<Reconstruction, Error> {
        self.queue.reconstruction(block)
    }

    pub fn verified(&self, block: u32) -> Result<bool, Error> {
        self.queue.verified(block)
    }

    pub fn offer(&self, block: u32) -> Result<Option<Offer>, Error> {
        self.queue.offer(block)
    }

    pub fn participant(&self, device: u16) -> Result<Participant, Error> {
        Ok(self.devices[self.device_index(device)?])
    }

    pub fn authenticate(&mut self, device: u16) -> Result<(), Error> {
        let membership = &mut self.device_mut(device)?.membership;
        match *membership {
            Membership::Discovered => *membership = Membership::Authenticated,
            Membership::Authenticated | Membership::Participating => {}
            Membership::Cancelled => return Err(Error::Invalid("LANA device is cancelled")),
        }
        Ok(())
    }

    pub fn consent(&mut self, device: u16) -> Result<(), Error> {
        let membership = &mut self.device_mut(device)?.membership;
        match *membership {
            Membership::Authenticated | Membership::Participating => {
                *membership = Membership::Participating;
            }
            Membership::Discovered => {
                return Err(Error::Invalid("LANA consent requires authentication"));
            }
            Membership::Cancelled => return Err(Error::Invalid("LANA device is cancelled")),
        }
        Ok(())
    }

    pub fn set_headroom(&mut self, device: u16, headroom_ppm: u32) -> Result<(), Error> {
        if headroom_ppm > crate::PPM {
            return Err(Error::Invalid("LANA thermal headroom"));
        }
        self.device_mut(device)?.headroom_ppm = headroom_ppm;
        Ok(())
    }

    /// Claim the earliest eligible block. A live offer on that block is dropped.
    pub fn native_begin(&mut self, source: Source) -> Result<Option<NativeClaim>, Error> {
        let claim = self.queue.begin_native(source)?;
        if let Some(claim) = claim {
            if let Some(device) = claim.superseded_device {
                self.release(device)?;
            }
        }
        Ok(claim)
    }

    pub fn native_complete(
        &mut self,
        block: u32,
        source: Source,
    ) -> Result<NativeCompletion, Error> {
        self.queue.complete_native(block, source)
    }

    /// Offer the furthest affordable blocks to the devices with the most headroom.
    pub fn issue(
        &mut self,
        source: Source,
        offers: &[ReturnOffer],
        budget: Budget,
    ) -> Result<Vec<Issued>, Error> {
        if !source.is_external() {
            return Err(Error::Invalid("LANA external source"));
        }
        let order = self.queue.reverse_candidates();
        let allowed: Vec<ReturnOffer> = offers
            .iter()
            .copied()
            .filter(|offer| self.form_allowed(offer.form))
            .collect();
        let choices = legology::select_reverse(&order, &allowed, budget)?;
        let count = u32::try_from(choices.len()).map_err(|_| Error::Limit("LANA plan"))?;
        let devices = rev::plan_assignments(&self.devices, count)?;
        let mut issued = Vec::with_capacity(devices.len());
        for (choice, device) in choices.into_iter().zip(devices) {
            if let Err(error) = self
                .queue
                .place_offer(choice.block, source, device, choice.form)
            {
                self.rollback(&issued)?;
                return Err(error);
            }
            if let Err(error) = self.bump(device) {
                let _ = self.queue.take_offer(choice.block);
                self.rollback(&issued)?;
                return Err(error);
            }
            issued.push(Issued {
                block: choice.block,
                device,
                source,
                form: choice.form,
                payload_bytes: choice.payload_bytes,
                compute_saving: choice.compute_saving,
            });
        }
        Ok(issued)
    }

    pub fn deliver(
        &mut self,
        block: u32,
        source: Source,
        device: u16,
        evidence: Evidence,
    ) -> Result<Outcome, Error> {
        if !source.is_external() {
            return Err(Error::Invalid("LANA external source"));
        }
        if let Some(offer) = self.queue.offer(block)? {
            if offer.source != source || offer.device != device {
                return Ok(Outcome::Rejected {
                    block,
                    reason: Reason::MismatchedOffer,
                });
            }
            if offer.form != evidence.form {
                self.consume_offer(block, source, device)?;
                return Ok(Outcome::Rejected {
                    block,
                    reason: Reason::Form,
                });
            }
        }
        let decision = admit::decide(
            &evidence,
            &Gate {
                contract: self.contract,
                trust: self.trust,
                resource_remaining: self.resource_remaining,
            },
        );
        match decision {
            Decision::Reject(reason) => {
                self.consume_offer(block, source, device)?;
                Ok(Outcome::Rejected { block, reason })
            }
            Decision::Admit => self.commit(block, source, device, evidence),
        }
    }

    /// Drop one offer. The block stays outstanding for the canonical chain.
    pub fn fail(&mut self, block: u32, source: Source, device: u16) -> Result<(), Error> {
        let offer = self
            .queue
            .offer(block)?
            .ok_or(Error::Invalid("LANA offer is not active"))?;
        if offer.source != source || offer.device != device {
            return Err(Error::Invalid("LANA offer does not match"));
        }
        self.consume_offer(block, source, device)
    }

    /// Stop a device and drop its offers. Returns how many offers were dropped.
    pub fn cancel(&mut self, device: u16) -> Result<u32, Error> {
        self.device_mut(device)?.membership = Membership::Cancelled;
        let offered: Vec<u32> = (0..self.queue.len())
            .filter_map(|index| {
                let block = index as u32;
                self.queue
                    .offer(block)
                    .ok()
                    .flatten()
                    .filter(|offer| offer.device == device)
                    .map(|_| block)
            })
            .collect();
        let cleared =
            u32::try_from(offered.len()).map_err(|_| Error::Limit("LANA cancellation"))?;
        for block in offered {
            self.queue.take_offer(block)?;
            self.release(device)?;
        }
        Ok(cleared)
    }

    fn commit(
        &mut self,
        block: u32,
        source: Source,
        device: u16,
        evidence: Evidence,
    ) -> Result<Outcome, Error> {
        if !evidence.form.reconstructs() {
            self.spend(evidence.resource_cost)?;
            let fresh = self.queue.mark_verified(block)?;
            self.consume_offer(block, source, device)?;
            if !fresh {
                self.refund(evidence.resource_cost)?;
                return Ok(Outcome::Duplicate {
                    block,
                    winner: None,
                });
            }
            return Ok(Outcome::Verification { block });
        }
        match self.queue.publish(block, source)? {
            Publish::Duplicate { winner } => {
                self.consume_offer(block, source, device)?;
                Ok(Outcome::Duplicate {
                    block,
                    winner: Some(winner),
                })
            }
            Publish::Admitted => {
                self.spend(evidence.resource_cost)?;
                self.consume_offer(block, source, device)?;
                Ok(Outcome::Reconstructed { block, source })
            }
        }
    }

    fn consume_offer(&mut self, block: u32, source: Source, device: u16) -> Result<(), Error> {
        if let Some(offer) = self.queue.offer(block)? {
            if offer.source == source && offer.device == device {
                self.queue.take_offer(block)?;
                self.release(device)?;
            }
        }
        Ok(())
    }

    fn rollback(&mut self, issued: &[Issued]) -> Result<(), Error> {
        for item in issued.iter().rev() {
            self.queue.take_offer(item.block)?;
            self.release(item.device)?;
        }
        Ok(())
    }

    fn bump(&mut self, device: u16) -> Result<(), Error> {
        let participant = self.device_mut(device)?;
        if participant.in_flight >= participant.quota {
            return Err(Error::Limit("LANA device quota"));
        }
        participant.in_flight += 1;
        Ok(())
    }

    fn release(&mut self, device: u16) -> Result<(), Error> {
        let participant = self.device_mut(device)?;
        participant.in_flight = participant
            .in_flight
            .checked_sub(1)
            .ok_or(Error::Invalid("LANA in-flight accounting"))?;
        Ok(())
    }

    fn spend(&mut self, cost: u64) -> Result<(), Error> {
        self.resource_remaining = self
            .resource_remaining
            .checked_sub(cost)
            .ok_or(Error::Limit("LANA resource budget"))?;
        Ok(())
    }

    fn refund(&mut self, cost: u64) -> Result<(), Error> {
        self.resource_remaining = self
            .resource_remaining
            .checked_add(cost)
            .ok_or(Error::Limit("LANA resource budget"))?;
        Ok(())
    }

    fn form_allowed(&self, form: ReturnForm) -> bool {
        let evidence = Evidence {
            form,
            fidelity_ok: true,
            integrity_ok: true,
            before_deadline: true,
            resource_cost: 0,
        };
        let gate = Gate {
            contract: self.contract,
            trust: self.trust,
            resource_remaining: u64::MAX,
        };
        matches!(admit::decide(&evidence, &gate), Decision::Admit)
    }

    fn device_index(&self, device: u16) -> Result<usize, Error> {
        self.devices
            .iter()
            .position(|participant| participant.id == device)
            .ok_or(Error::Invalid("LANA device"))
    }

    fn device_mut(&mut self, device: u16) -> Result<&mut Participant, Error> {
        let index = self.device_index(device)?;
        Ok(&mut self.devices[index])
    }
}
