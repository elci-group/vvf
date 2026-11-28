// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact discrete colour palettes (DCSS §6.2 palette expert, §12.2 discrete
//! colour populations): a sorted, deduplicated RGB8 population with
//! deterministic exact-match indexing. Misses are reported to the caller and
//! never silently clipped (DCSS §6.5), so the wire escape decision stays
//! outside this type.
use crate::{add, bounded, mul, Error, Rgb};

/// Upper bound on distinct entries accepted in one [`Palette`]; enforced
/// before any allocation or value scan.
pub const MAX_PALETTE_ENTRIES: usize = 65_536;

/// Wire bytes carried by one escaped out-of-palette sample.
const ESCAPE_BYTES: usize = 3;

/// An exact discrete colour palette: the distinct RGB8 colours a region
/// actually uses, held sorted and deduplicated. Sorting is normative, not
/// incidental: lexicographic order assigns indices `0..n` deterministically
/// from the colour values alone, so encoder and decoder derive identical
/// indices without transmitting an order alongside the palette. Lookup is
/// exact; a colour outside the population yields `None`, never a nearest
/// match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    colours: Vec<Rgb>,
}

impl Palette {
    /// Validate and take ownership of `colours`. The population must be
    /// non-empty and at most [`MAX_PALETTE_ENTRIES`] distinct colours; the
    /// bound is enforced and backed by a checked allocation reserve before
    /// any colour is inspected. Input order is irrelevant: entries are
    /// sorted lexicographically and deduplicated on acceptance.
    pub fn new(colours: Vec<Rgb>) -> Result<Self, Error> {
        if colours.is_empty() {
            return Err(Error::Invalid("empty palette"));
        }
        bounded(colours.len(), MAX_PALETTE_ENTRIES, "palette entries")?;
        let mut colours = colours;
        colours
            .try_reserve_exact(colours.len())
            .map_err(|_| Error::Limit("palette allocation"))?;
        colours.sort_unstable();
        colours.dedup();
        Ok(Self { colours })
    }

    pub fn len(&self) -> usize {
        self.colours.len()
    }

    pub fn is_empty(&self) -> bool {
        self.colours.is_empty()
    }

    pub fn colours(&self) -> &[Rgb] {
        &self.colours
    }

    pub fn contains(&self, rgb: Rgb) -> bool {
        self.colours.binary_search(&rgb).is_ok()
    }

    /// Exact-match binary search. `None` on miss: the caller owns the wire
    /// escape decision (DCSS §6.5); palettes never clip.
    pub fn index_of(&self, rgb: Rgb) -> Option<u16> {
        self.colours.binary_search(&rgb).ok()?.try_into().ok()
    }

    /// Colour stored at `index`; out-of-range indices are invalid.
    pub fn colour(&self, index: u16) -> Result<Rgb, Error> {
        self.colours
            .get(usize::from(index))
            .copied()
            .ok_or(Error::Invalid("palette index"))
    }

    /// Bytes per index on the wire (DCSS §6.3): a single-colour palette is
    /// one persistent value and transmits zero bits per sample; up to 256
    /// colours transmit one byte; anything larger (up to
    /// [`MAX_PALETTE_ENTRIES`]) transmits two.
    pub fn index_width(&self) -> usize {
        match self.len() {
            1 => 0,
            n if n <= 256 => 1,
            _ => 2,
        }
    }

    /// Total wire cost of encoding `samples` against this palette. The
    /// formula is `3 * entries + hits * w + misses * (w + 3)` where `w` is
    /// [`Self::index_width`]: each palette entry is transmitted once as a
    /// 3-byte colour, each in-population sample costs `w` index bytes, and
    /// each miss costs `w` bytes for the escape marker plus 3 bytes carrying
    /// the raw colour. All arithmetic is checked.
    pub fn population_cost(&self, samples: &[Rgb]) -> Result<usize, Error> {
        let width = self.index_width();
        let mut hits = 0usize;
        let mut misses = 0usize;
        for sample in samples {
            if self.contains(*sample) {
                hits = add(hits, 1)?;
            } else {
                misses = add(misses, 1)?;
            }
        }
        let sample_cost = add(mul(hits, width)?, mul(misses, add(width, ESCAPE_BYTES)?)?)?;
        add(sample_cost, mul(self.len(), ESCAPE_BYTES)?)
    }
}

/// Build a palette from observed samples by sorting and deduplicating them;
/// identical to [`Palette::new`] over the collected distinct set.
pub fn fit_palette(samples: &[Rgb]) -> Result<Palette, Error> {
    let mut observed = samples.to_vec();
    observed.sort_unstable();
    observed.dedup();
    Palette::new(observed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_deduplicates_sorts_and_is_deterministic() {
        let palette = Palette::new(vec![[200, 1, 0], [3, 4, 5], [3, 4, 5], [0, 0, 255]]).unwrap();
        assert_eq!(palette.colours(), &[[0, 0, 255], [3, 4, 5], [200, 1, 0]]);
        assert_eq!(palette.len(), 3);
        assert!(!palette.is_empty());
        assert_eq!(
            Palette::new(vec![[3, 4, 5], [200, 1, 0], [0, 0, 255]]).unwrap(),
            palette
        );
        assert_eq!(
            Palette::new(Vec::new()),
            Err(Error::Invalid("empty palette"))
        );
        let over = vec![[9; 3]; MAX_PALETTE_ENTRIES + 1];
        assert_eq!(Palette::new(over), Err(Error::Limit("palette entries")));
    }

    #[test]
    fn index_of_matches_exactly_and_colour_rejects_out_of_range() {
        let palette = Palette::new(vec![[10, 20, 30], [10, 20, 31], [255, 0, 0]]).unwrap();
        assert_eq!(palette.index_of([10, 20, 30]), Some(0));
        assert_eq!(palette.index_of([10, 20, 31]), Some(1));
        assert_eq!(palette.index_of([255, 0, 0]), Some(2));
        assert_eq!(palette.index_of([10, 20, 32]), None);
        assert!(palette.contains([10, 20, 31]));
        assert!(!palette.contains([10, 20, 32]));
        assert_eq!(palette.colour(0), Ok([10, 20, 30]));
        assert_eq!(palette.colour(2), Ok([255, 0, 0]));
        assert_eq!(palette.colour(3), Err(Error::Invalid("palette index")));
        assert_eq!(
            palette.colour(u16::MAX),
            Err(Error::Invalid("palette index"))
        );
    }

    fn grid(count: usize) -> Vec<Rgb> {
        (0..count)
            .map(|index| [(index / 256) as u8, (index % 256) as u8, 0])
            .collect()
    }

    #[test]
    fn index_width_follows_the_zero_one_two_byte_boundaries() {
        for (count, width) in [(1usize, 0usize), (2, 1), (256, 1), (257, 2), (65_536, 2)] {
            assert_eq!(
                Palette::new(grid(count)).unwrap().index_width(),
                width,
                "count {count}"
            );
        }
        let mut over = grid(MAX_PALETTE_ENTRIES);
        over.push([0, 0, 1]);
        assert_eq!(Palette::new(over), Err(Error::Limit("palette entries")));
    }

    #[test]
    fn population_cost_matches_the_hand_computed_formula() {
        let palette = Palette::new(vec![[10, 20, 30], [10, 20, 31], [255, 0, 0]]).unwrap();
        let samples = [[255, 0, 0], [1, 2, 3], [10, 20, 30], [255, 0, 0]];
        assert_eq!(palette.population_cost(&samples), Ok(16));
        assert_eq!(palette.population_cost(&[]), Ok(9));
        let single = Palette::new(vec![[7; 3]]).unwrap();
        assert_eq!(single.population_cost(&[[7; 3], [8, 8, 8]]), Ok(6));
    }

    #[test]
    fn fit_palette_equals_new_over_the_distinct_sample_set() {
        let samples = [[9, 9, 9], [1, 2, 3], [9, 9, 9], [255, 0, 0]];
        let fitted = fit_palette(&samples).unwrap();
        let manual = Palette::new(samples.to_vec()).unwrap();
        assert_eq!(fitted, manual);
        assert_eq!(fitted.colours(), &[[1, 2, 3], [9, 9, 9], [255, 0, 0]]);
        assert_eq!(fit_palette(&[]), Err(Error::Invalid("empty palette")));
    }
}
