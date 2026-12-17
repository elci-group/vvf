// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Title-assigned memory and worker ceiling.

use crate::host::Host;
use vvf_core::Error;

/// Bytes and workers the title gives this decoder.
///
/// `bytes` is a ceiling inside the console's game-memory pool. `workers` is
/// a ceiling of one through seven. `scanouts` is 1, or 2 when the title
/// holds the previous frame while the next one is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    bytes: usize,
    workers: usize,
    scanouts: usize,
}

impl Budget {
    pub fn new(host: &Host, bytes: usize, workers: usize, scanouts: usize) -> Result<Self, Error> {
        if bytes == 0 || bytes > host.game_memory() {
            return Err(Error::Limit("ps4 budget"));
        }
        if workers == 0 || workers > usize::from(host.title_cores()) {
            return Err(Error::Limit("ps4 workers"));
        }
        if scanouts == 0 || scanouts > 2 {
            return Err(Error::Limit("ps4 scanouts"));
        }
        Ok(Self {
            bytes,
            workers,
            scanouts,
        })
    }

    /// 256 MiB, six workers, two scanouts. One title core stays free for
    /// presentation. The size fits both game-memory pools and a 1080p
    /// double-buffered scanout with room for the reference decoder.
    pub fn playback(host: &Host) -> Result<Self, Error> {
        Self::new(host, 256 << 20, 6, 2)
    }

    pub fn bytes(self) -> usize {
        self.bytes
    }

    pub fn workers(self) -> usize {
        self.workers
    }

    pub fn scanouts(self) -> usize {
        self.scanouts
    }
}

/// How an opened file sits inside [`Budget`].
///
/// `kept_bytes` is what this decoder retains: a parsed scene, a samples
/// file, or a tiled index plus a memory-backed file. `decoder_floor` is the
/// smallest working set the reference call is known to need for one frame.
/// `decoder_bytes` is the cap actually handed to that call. `scanout_bytes`
/// is reserved for the BGRA buffers. The four fields are exact sizes of
/// those terms. They are not peak RSS, and they do not include allocator
/// overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account {
    pub kept_bytes: usize,
    pub decoder_floor: usize,
    pub scanout_bytes: usize,
    pub decoder_bytes: usize,
}

impl Account {
    pub fn total(self) -> Result<usize, Error> {
        self.kept_bytes
            .checked_add(self.decoder_bytes)
            .and_then(|sum| sum.checked_add(self.scanout_bytes))
            .ok_or(Error::Limit("ps4 budget"))
    }
}

pub(crate) fn assign(
    budget: Budget,
    kept: usize,
    scanout: usize,
    floor: usize,
) -> Result<Account, Error> {
    let fixed = kept
        .checked_add(scanout)
        .ok_or(Error::Limit("ps4 budget"))?;
    let need = fixed.checked_add(floor).ok_or(Error::Limit("ps4 budget"))?;
    if need > budget.bytes {
        return Err(Error::Limit("ps4 budget"));
    }
    Ok(Account {
        kept_bytes: kept,
        decoder_floor: floor,
        scanout_bytes: scanout,
        decoder_bytes: budget.bytes - fixed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Host;

    #[test]
    fn budget_stays_inside_the_console() {
        let base = Host::base();
        let pro = Host::pro();
        assert!(Budget::new(&base, 0, 1, 1).is_err());
        assert!(Budget::new(&base, base.game_memory() + 1, 1, 1).is_err());
        assert!(Budget::new(&pro, base.game_memory() + 1, 1, 1).is_ok());
        assert!(Budget::new(&base, 1, 0, 1).is_err());
        assert!(Budget::new(&base, 1, 8, 1).is_err());
        assert!(Budget::new(&base, 1, 7, 1).is_ok());
        assert!(Budget::new(&base, 1, 1, 0).is_err());
        assert!(Budget::new(&base, 1, 1, 3).is_err());
        let playback = Budget::playback(&base).unwrap();
        assert_eq!(playback.bytes(), 256 << 20);
        assert_eq!(playback.workers(), 6);
        assert_eq!(playback.scanouts(), 2);
    }

    #[test]
    fn assign_gives_the_remainder_to_the_decoder() {
        let budget = Budget::new(&Host::base(), 1000, 1, 1).unwrap();
        let account = assign(budget, 100, 50, 200).unwrap();
        assert_eq!(account.decoder_bytes, 850);
        assert_eq!(account.total().unwrap(), 1000);
        assert_eq!(
            assign(budget, 100, 50, 851).unwrap_err(),
            Error::Limit("ps4 budget")
        );
    }
}
