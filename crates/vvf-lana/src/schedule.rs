// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bidirectional assignment over one dependency graph.
//!
//! Native CPU and GPU take the earliest eligible open block. LANA and GBR may
//! be offered the latest eligible open block. An offer is not a claim: the
//! forward scan still reconstructs that block. Admission publishes the first
//! finished reconstruction. Dependencies are unchanged by direction.

use crate::returns::ReturnForm;
use crate::{Error, MAX_BLOCKS, MAX_PREDECESSORS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    NativeCpu,
    NativeGpu,
    Lana,
    Gbr,
}

impl Source {
    pub const fn is_native(self) -> bool {
        matches!(self, Self::NativeCpu | Self::NativeGpu)
    }

    pub const fn is_external(self) -> bool {
        matches!(self, Self::Lana | Self::Gbr)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconstruction {
    Outstanding,
    Claimed(Source),
    Admitted(Source),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub source: Source,
    pub device: u16,
    pub form: ReturnForm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeClaim {
    pub block: u32,
    pub superseded_device: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCompletion {
    Admitted,
    Duplicate { winner: Source },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publish {
    Admitted,
    Duplicate { winner: Source },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Open,
    Admitted(Source),
}

#[derive(Clone, Debug)]
pub struct Queue {
    preds: Vec<Vec<u32>>,
    slot: Vec<Slot>,
    owner: Vec<Option<Source>>,
    offer: Vec<Option<Offer>>,
    verified: Vec<bool>,
}

impl Queue {
    pub fn new(predecessors: &[Vec<u32>]) -> Result<Self, Error> {
        validate(predecessors)?;
        let len = predecessors.len();
        Ok(Self {
            preds: predecessors.to_vec(),
            slot: vec![Slot::Open; len],
            owner: vec![None; len],
            offer: vec![None; len],
            verified: vec![false; len],
        })
    }

    pub fn len(&self) -> usize {
        self.preds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.preds.is_empty()
    }

    pub fn frame_admitted(&self) -> bool {
        self.slot
            .iter()
            .all(|slot| matches!(slot, Slot::Admitted(_)))
    }

    pub fn reconstruction(&self, block: u32) -> Result<Reconstruction, Error> {
        let index = self.index(block)?;
        Ok(match self.slot[index] {
            Slot::Admitted(source) => Reconstruction::Admitted(source),
            Slot::Open => match self.owner[index] {
                Some(source) => Reconstruction::Claimed(source),
                None => Reconstruction::Outstanding,
            },
        })
    }

    pub fn native_claim(&self, block: u32) -> Result<Option<Source>, Error> {
        Ok(self.owner[self.index(block)?])
    }

    pub fn offer(&self, block: u32) -> Result<Option<Offer>, Error> {
        Ok(self.offer[self.index(block)?])
    }

    pub fn verified(&self, block: u32) -> Result<bool, Error> {
        Ok(self.verified[self.index(block)?])
    }

    /// Blocks that can be offered, furthest first.
    pub fn reverse_candidates(&self) -> Vec<u32> {
        (0..self.len())
            .rev()
            .filter(|&index| self.offerable(index))
            .map(|index| index as u32)
            .collect()
    }

    pub fn forward_block(&self) -> Option<u32> {
        (0..self.len())
            .find(|&index| self.claimable(index))
            .map(|index| index as u32)
    }

    pub fn begin_native(&mut self, source: Source) -> Result<Option<NativeClaim>, Error> {
        if !source.is_native() {
            return Err(Error::Invalid("LANA native source"));
        }
        let Some(block) = self.forward_block() else {
            return Ok(None);
        };
        let index = block as usize;
        self.owner[index] = Some(source);
        let superseded_device = self.offer[index].take().map(|offer| offer.device);
        Ok(Some(NativeClaim {
            block,
            superseded_device,
        }))
    }

    pub fn complete_native(
        &mut self,
        block: u32,
        source: Source,
    ) -> Result<NativeCompletion, Error> {
        if !source.is_native() {
            return Err(Error::Invalid("LANA native source"));
        }
        let index = self.index(block)?;
        if self.owner[index] != Some(source) {
            return Err(Error::Invalid(
                "LANA native completion has no matching claim",
            ));
        }
        self.owner[index] = None;
        Ok(match self.slot[index] {
            Slot::Admitted(winner) => NativeCompletion::Duplicate { winner },
            Slot::Open => {
                self.slot[index] = Slot::Admitted(source);
                self.offer[index] = None;
                NativeCompletion::Admitted
            }
        })
    }

    pub fn place_offer(
        &mut self,
        block: u32,
        source: Source,
        device: u16,
        form: ReturnForm,
    ) -> Result<(), Error> {
        if !source.is_external() {
            return Err(Error::Invalid("LANA external source"));
        }
        let index = self.index(block)?;
        if !self.offerable(index) {
            return Err(Error::Invalid("LANA block is not open for an offer"));
        }
        self.offer[index] = Some(Offer {
            source,
            device,
            form,
        });
        Ok(())
    }

    pub fn take_offer(&mut self, block: u32) -> Result<Option<Offer>, Error> {
        let index = self.index(block)?;
        Ok(self.offer[index].take())
    }

    /// Publish an external reconstruction if the block is still open.
    ///
    /// A native claim already in flight does not block publication. The native
    /// completion then observes [`NativeCompletion::Duplicate`].
    pub fn publish(&mut self, block: u32, source: Source) -> Result<Publish, Error> {
        if !source.is_external() {
            return Err(Error::Invalid("LANA external source"));
        }
        let index = self.index(block)?;
        Ok(match self.slot[index] {
            Slot::Admitted(winner) => Publish::Duplicate { winner },
            Slot::Open => {
                self.slot[index] = Slot::Admitted(source);
                Publish::Admitted
            }
        })
    }

    /// Record delegated verification. Returns false when it was already recorded.
    pub fn mark_verified(&mut self, block: u32) -> Result<bool, Error> {
        let index = self.index(block)?;
        if self.verified[index] {
            return Ok(false);
        }
        self.verified[index] = true;
        Ok(true)
    }

    fn index(&self, block: u32) -> Result<usize, Error> {
        let index = block as usize;
        if index >= self.len() {
            return Err(Error::Invalid("LANA block"));
        }
        Ok(index)
    }

    fn preds_admitted(&self, index: usize) -> bool {
        self.preds[index]
            .iter()
            .all(|&pred| matches!(self.slot[pred as usize], Slot::Admitted(_)))
    }

    fn claimable(&self, index: usize) -> bool {
        self.slot[index] == Slot::Open && self.owner[index].is_none() && self.preds_admitted(index)
    }

    fn offerable(&self, index: usize) -> bool {
        self.claimable(index) && self.offer[index].is_none()
    }
}

fn validate(predecessors: &[Vec<u32>]) -> Result<(), Error> {
    if predecessors.len() > MAX_BLOCKS {
        return Err(Error::Limit("LANA blocks"));
    }
    for (index, preds) in predecessors.iter().enumerate() {
        if preds.len() > MAX_PREDECESSORS {
            return Err(Error::Limit("LANA predecessors"));
        }
        let mut ordered = preds.clone();
        ordered.sort_unstable();
        if ordered.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Invalid("LANA duplicate predecessor"));
        }
        for &pred in preds {
            if pred as usize >= predecessors.len() || pred as usize == index {
                return Err(Error::Invalid("LANA predecessor"));
            }
        }
    }
    if !acyclic(predecessors) {
        return Err(Error::Invalid("LANA dependency cycle"));
    }
    Ok(())
}

fn acyclic(predecessors: &[Vec<u32>]) -> bool {
    let len = predecessors.len();
    let mut indegree = vec![0u32; len];
    let mut successors = vec![Vec::new(); len];
    for (index, preds) in predecessors.iter().enumerate() {
        indegree[index] = preds.len() as u32;
        for &pred in preds {
            successors[pred as usize].push(index);
        }
    }
    let mut ready: Vec<usize> = indegree
        .iter()
        .enumerate()
        .filter_map(|(index, degree)| (*degree == 0).then_some(index))
        .collect();
    let mut seen = 0usize;
    let mut head = 0usize;
    while head < ready.len() {
        let index = ready[head];
        head += 1;
        seen += 1;
        for &successor in &successors[index] {
            indegree[successor] -= 1;
            if indegree[successor] == 0 {
                ready.push(successor);
            }
        }
    }
    seen == len
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::returns::ReturnForm;

    fn independent(count: usize) -> Queue {
        Queue::new(&vec![Vec::new(); count]).unwrap()
    }

    #[test]
    fn forward_takes_the_earliest_and_reverse_lists_the_latest() {
        let queue = independent(8);
        assert_eq!(queue.forward_block(), Some(0));
        assert_eq!(queue.reverse_candidates()[0], 7);
    }

    #[test]
    fn an_offer_does_not_stop_the_forward_chain() {
        let mut queue = independent(4);
        queue
            .place_offer(3, Source::Lana, 9, ReturnForm::Pixels)
            .unwrap();
        assert_eq!(queue.forward_block(), Some(0));
        let claim = queue.begin_native(Source::NativeCpu).unwrap().unwrap();
        assert_eq!(claim.block, 0);
        assert_eq!(claim.superseded_device, None);
        for block in 0..3 {
            queue.complete_native(block, Source::NativeCpu).unwrap();
            queue.begin_native(Source::NativeCpu).unwrap();
        }
        let claim = queue.native_claim(3).unwrap();
        assert_eq!(claim, Some(Source::NativeCpu));
        assert!(queue.offer(3).unwrap().is_none());
    }

    #[test]
    fn admitted_work_is_skipped_and_a_lost_race_is_a_duplicate() {
        let mut queue = independent(2);
        queue.publish(1, Source::Lana).unwrap();
        let claim = queue.begin_native(Source::NativeCpu).unwrap().unwrap();
        assert_eq!(claim.block, 0);
        queue.complete_native(0, Source::NativeCpu).unwrap();
        assert!(queue.begin_native(Source::NativeGpu).unwrap().is_none());
        assert!(queue.frame_admitted());

        let mut queue = independent(1);
        queue.begin_native(Source::NativeCpu).unwrap();
        assert_eq!(queue.publish(0, Source::Gbr).unwrap(), Publish::Admitted);
        assert_eq!(
            queue.complete_native(0, Source::NativeCpu).unwrap(),
            NativeCompletion::Duplicate {
                winner: Source::Gbr
            }
        );
    }

    #[test]
    fn reverse_assignment_waits_for_predecessors() {
        let mut queue = Queue::new(&[Vec::new(), vec![0], vec![1]]).unwrap();
        assert_eq!(queue.reverse_candidates(), vec![0]);
        queue.publish(0, Source::Lana).unwrap();
        assert_eq!(queue.reverse_candidates(), vec![1]);
        queue.complete_native(0, Source::NativeCpu).unwrap_err();
    }

    #[test]
    fn cycles_and_self_dependencies_are_rejected() {
        assert_eq!(
            Queue::new(&[vec![1], vec![0]]).unwrap_err(),
            Error::Invalid("LANA dependency cycle")
        );
        assert_eq!(
            Queue::new(&[vec![0]]).unwrap_err(),
            Error::Invalid("LANA predecessor")
        );
    }

    #[test]
    fn verification_does_not_admit_the_frame() {
        let mut queue = independent(1);
        assert!(queue.mark_verified(0).unwrap());
        assert!(!queue.mark_verified(0).unwrap());
        assert!(!queue.frame_admitted());
        assert_eq!(
            queue.reconstruction(0).unwrap(),
            Reconstruction::Outstanding
        );
    }
}
