// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Published PlayStation 4 and PlayStation 4 Pro limits the decoder enforces.
//!
//! Clocks, core count, memory pool and display size come from Sony's public
//! specification and the developer split recorded for the retail system:
//! eight Jaguar cores at 1.6 GHz (2.13 GHz on Pro), one core kept by the
//! system, 8 GB of GDDR5 of which 5 GB is the base game pool and 5.5 GB is
//! the Pro game pool. Those pools are counted here as binary gibibytes
//! because the 8 GB part is 8 × 2^30 bytes. They are ceilings, not a
//! measurement from a console.

use vvf_core::Error;

const GIB: usize = 1 << 30;
const MIB: usize = 1 << 20;

/// Which retail console the budget is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// CUH-1xxx / CUH-2xxx. Display ceiling 1920×1080.
    Base,
    /// CUH-7xxx. Display ceiling 3840×2160.
    Pro,
}

/// One retail console's decoder ceilings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Host {
    kind: Kind,
    cpu_hz: u32,
    title_cores: u8,
    game_memory: usize,
    max_width: u32,
    max_height: u32,
    l2_bytes: usize,
}

impl Host {
    /// Base PlayStation 4.
    pub fn base() -> Self {
        Self {
            kind: Kind::Base,
            cpu_hz: 1_600_000_000,
            title_cores: 7,
            game_memory: 5 * GIB,
            max_width: 1920,
            max_height: 1080,
            l2_bytes: 4 * MIB,
        }
    }

    /// PlayStation 4 Pro.
    pub fn pro() -> Self {
        Self {
            kind: Kind::Pro,
            cpu_hz: 2_130_000_000,
            title_cores: 7,
            game_memory: 5 * GIB + 512 * MIB,
            max_width: 3840,
            max_height: 2160,
            l2_bytes: 4 * MIB,
        }
    }

    pub fn kind(self) -> Kind {
        self.kind
    }

    pub fn cpu_hz(self) -> u32 {
        self.cpu_hz
    }

    /// Cores a title may run. One of the eight Jaguar cores stays with the system.
    pub fn title_cores(self) -> u8 {
        self.title_cores
    }

    /// Published game-memory pool, in bytes.
    pub fn game_memory(self) -> usize {
        self.game_memory
    }

    pub fn max_width(self) -> u32 {
        self.max_width
    }

    pub fn max_height(self) -> u32 {
        self.max_height
    }

    /// Combined L2 of the two Jaguar clusters (2 × 2 MiB).
    pub fn l2_bytes(self) -> usize {
        self.l2_bytes
    }

    /// Whether a non-empty picture fits this console's display ceiling.
    pub fn admits_picture(self, width: u32, height: u32) -> bool {
        width > 0 && height > 0 && width <= self.max_width && height <= self.max_height
    }

    pub(crate) fn require_picture(self, width: u32, height: u32) -> Result<(), Error> {
        if width == 0 || height == 0 || self.admits_picture(width, height) {
            Ok(())
        } else {
            Err(Error::Limit("ps4 picture"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_ceilings_stay_put() {
        let base = Host::base();
        let pro = Host::pro();
        assert_eq!(base.kind(), Kind::Base);
        assert_eq!(pro.kind(), Kind::Pro);
        assert_eq!(base.cpu_hz(), 1_600_000_000);
        assert_eq!(pro.cpu_hz(), 2_130_000_000);
        assert_eq!(base.title_cores(), 7);
        assert_eq!(pro.title_cores(), 7);
        assert_eq!(base.game_memory(), 5 * GIB);
        assert_eq!(pro.game_memory(), 5 * GIB + 512 * MIB);
        assert_eq!(base.l2_bytes(), 4 * MIB);
        assert!(base.admits_picture(1920, 1080));
        assert!(!base.admits_picture(1920, 1081));
        assert!(!base.admits_picture(3840, 2160));
        assert!(pro.admits_picture(3840, 2160));
        assert!(base.require_picture(0, 1).is_ok());
        assert_eq!(
            base.require_picture(1921, 1),
            Err(Error::Limit("ps4 picture"))
        );
    }
}
