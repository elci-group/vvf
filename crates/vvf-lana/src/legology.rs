// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Structure-aware choice of which ready blocks are worth returning.
//!
//! The caller supplies blocks in the order they should be considered. LANA
//! passes them far-to-near, so a farther acceptable block keeps its place
//! ahead of a nearer one. Inside one block, the form with the greatest
//! saving per payload byte is kept. This is a deterministic filter, not an
//! optimal solver, and it does not assign devices.

use crate::returns::ReturnForm;
use crate::{Error, PPM};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub block: u32,
    pub form: ReturnForm,
    pub payload_bytes: u64,
    pub compute_saving: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_bytes: u64,
    /// Minimum saving per payload byte, in millionths of a work unit.
    /// Zero keeps every offer with a positive saving and a positive size.
    pub min_saving_per_byte_ppm: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub block: u32,
    pub form: ReturnForm,
    pub payload_bytes: u64,
    pub compute_saving: u64,
    /// `compute_saving × PPM / payload_bytes`, truncated.
    pub score_ppm: u64,
}

/// Walk `blocks_far_to_near` and keep at most one affordable form per block.
pub fn select_reverse(
    blocks_far_to_near: &[u32],
    offers: &[Offer],
    budget: Budget,
) -> Result<Vec<Choice>, Error> {
    let mut remaining = budget.max_bytes;
    let mut chosen = Vec::new();
    for block in blocks_far_to_near {
        let Some(best) = best_form(*block, offers, remaining, budget.min_saving_per_byte_ppm)?
        else {
            continue;
        };
        remaining = remaining
            .checked_sub(best.payload_bytes)
            .ok_or(Error::Limit("LANA return budget"))?;
        chosen.push(best);
    }
    Ok(chosen)
}

fn best_form(
    block: u32,
    offers: &[Offer],
    remaining: u64,
    min_saving_per_byte_ppm: u64,
) -> Result<Option<Choice>, Error> {
    let mut best: Option<Offer> = None;
    for offer in offers.iter().copied().filter(|offer| offer.block == block) {
        if offer.payload_bytes == 0 || offer.compute_saving == 0 {
            continue;
        }
        if offer.payload_bytes > remaining || !clears_bar(offer, min_saving_per_byte_ppm) {
            continue;
        }
        best = Some(match best {
            None => offer,
            Some(current) if prefer(offer, current) => offer,
            Some(current) => current,
        });
    }
    best.map(choice).transpose()
}

fn clears_bar(offer: Offer, min_saving_per_byte_ppm: u64) -> bool {
    u128::from(offer.compute_saving) * u128::from(PPM)
        >= u128::from(offer.payload_bytes) * u128::from(min_saving_per_byte_ppm)
}

/// Higher saving per byte, then a smaller payload, then the earlier form.
fn prefer(candidate: Offer, current: Offer) -> bool {
    let left = u128::from(candidate.compute_saving) * u128::from(current.payload_bytes);
    let right = u128::from(current.compute_saving) * u128::from(candidate.payload_bytes);
    left > right
        || (left == right && candidate.payload_bytes < current.payload_bytes)
        || (left == right
            && candidate.payload_bytes == current.payload_bytes
            && candidate.form < current.form)
}

fn choice(offer: Offer) -> Result<Choice, Error> {
    let score =
        u128::from(offer.compute_saving) * u128::from(PPM) / u128::from(offer.payload_bytes);
    Ok(Choice {
        block: offer.block,
        form: offer.form,
        payload_bytes: offer.payload_bytes,
        compute_saving: offer.compute_saving,
        score_ppm: u64::try_from(score).map_err(|_| Error::Limit("LANA return score"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(block: u32, form: ReturnForm, bytes: u64, saving: u64) -> Offer {
        Offer {
            block,
            form,
            payload_bytes: bytes,
            compute_saving: saving,
        }
    }

    #[test]
    fn farther_acceptable_block_stays_ahead_of_a_better_near_ratio() {
        let choices = select_reverse(
            &[3, 1],
            &[
                offer(3, ReturnForm::Pixels, 1_000, 1_000),
                offer(1, ReturnForm::Programme, 100, 100_000),
            ],
            Budget {
                max_bytes: 2_000,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap();
        assert_eq!(choices[0].block, 3);
        assert_eq!(choices[1].block, 1);
    }

    #[test]
    fn a_block_that_fails_the_bar_is_skipped_for_the_next_nearer_one() {
        let choices = select_reverse(
            &[3, 1],
            &[
                offer(3, ReturnForm::Pixels, 10_000, 1),
                offer(1, ReturnForm::Programme, 100, 10_000),
            ],
            Budget {
                max_bytes: 10_000,
                min_saving_per_byte_ppm: u64::from(PPM),
            },
        )
        .unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].block, 1);
        assert_eq!(choices[0].form, ReturnForm::Programme);
    }

    #[test]
    fn one_block_keeps_the_form_that_fits_and_saves_more_per_byte() {
        let choices = select_reverse(
            &[0],
            &[
                offer(0, ReturnForm::Pixels, 1_000, 1_000),
                offer(0, ReturnForm::Programme, 100, 1_000),
            ],
            Budget {
                max_bytes: 100,
                min_saving_per_byte_ppm: 0,
            },
        )
        .unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].form, ReturnForm::Programme);
        assert_eq!(choices[0].score_ppm, 10_000_000);
    }
}
