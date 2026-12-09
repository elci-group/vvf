// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Receiver history for closed-loop delivery prediction.
//!
//! Samples stored here are the samples the receiver has already reconstructed.
//! The archival decoder never reads this state.

use super::CLAMP;

#[derive(Clone, Debug)]
pub struct History {
    buf: [i64; 32],
    len: usize,
    pos: usize,
}

impl History {
    pub fn new(order: usize) -> Self {
        Self {
            buf: [0; 32],
            len: order.min(32),
            pos: 0,
        }
    }

    pub fn reset(&mut self, oldest_first: &[i64]) {
        self.buf = [0; 32];
        self.pos = 0;
        if self.len == 0 {
            return;
        }
        let start = oldest_first.len().saturating_sub(self.len);
        for &sample in &oldest_first[start..] {
            self.push(sample);
        }
    }

    pub fn push(&mut self, sample: i64) {
        if self.len == 0 {
            return;
        }
        self.buf[self.pos % self.len] = sample.clamp(-CLAMP, CLAMP);
        self.pos += 1;
    }

    /// Newest sample is coefficient 0. Fails closed on an i64 product overflow.
    pub fn predict(&self, coefs: &[i64], shift: u8) -> Result<i64, ()> {
        if self.len == 0 || coefs.is_empty() {
            return Ok(0);
        }
        let mut acc = 0i64;
        let n = coefs.len().min(self.len);
        for (age, coef) in coefs.iter().enumerate().take(n) {
            let product = coef.checked_mul(self.past(age)).ok_or(())?;
            acc = acc.checked_add(product).ok_or(())?;
        }
        Ok(acc >> u32::from(shift.min(62)))
    }

    fn past(&self, age: usize) -> i64 {
        if self.len == 0 || age >= self.len {
            return 0;
        }
        let idx = (self.pos + self.len - 1 - age) % self.len;
        self.buf[idx]
    }
}
