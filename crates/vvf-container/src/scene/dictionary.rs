// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shared-function template planning and emission: reference-relative
//! linear and piecewise gate functions stored once and referenced by 16-bit
//! index from pixel gates. Decoding lives in `dictionary_read`.
use super::Work;
use crate::{add, count, mul, HEADER_BYTES};
use std::collections::HashMap;
use vvf_core::{Error, Gate, GateKind, Rgb, Scene};

#[derive(Clone, Copy)]
pub(super) struct Candidate<'a> {
    gate: &'a Gate,
    uses: usize,
}

/// A gate's reference-relative function: two function gates are `equal`
/// exactly when their keys are equal.
#[derive(Hash, PartialEq, Eq)]
enum FunctionKey {
    Linear([i16; 3]),
    Piecewise(Vec<(u32, [i16; 3])>),
}

fn function_key(gate: &Gate) -> Option<FunctionKey> {
    match &gate.kind {
        GateKind::Linear { end } => Some(FunctionKey::Linear(delta(*end, gate.reference))),
        GateKind::PiecewiseLinear { knots } => Some(FunctionKey::Piecewise(
            knots
                .iter()
                .map(|(offset, rgb)| (*offset, delta(*rgb, gate.reference)))
                .collect(),
        )),
        _ => None,
    }
}

/// The ordered shared-function entries with a hash index over them.
///
/// Entries are pairwise distinct, so the first entry `equal` to a gate is its
/// only match, and the index returns the same position an ordered scan
/// would. `find` charges exactly the work that scan charged: one unit per
/// entry compared, plus the knot count for every compared piecewise entry
/// with the gate's knot count (`same_len_upto` counts those per position).
pub(super) struct Dictionary<'a> {
    entries: Vec<Candidate<'a>>,
    index: HashMap<FunctionKey, usize>,
    same_len_upto: Vec<usize>,
    same_len_total: HashMap<usize, usize>,
}

impl<'a> Dictionary<'a> {
    pub(super) fn new(entries: Vec<Candidate<'a>>) -> Self {
        let mut dictionary = Self {
            entries: Vec::new(),
            index: HashMap::new(),
            same_len_upto: Vec::new(),
            same_len_total: HashMap::new(),
        };
        dictionary.rebuild(entries);
        dictionary
    }
    fn rebuild(&mut self, entries: Vec<Candidate<'a>>) {
        self.entries = entries;
        self.index.clear();
        self.same_len_upto.clear();
        self.same_len_total.clear();
        for position in 0..self.entries.len() {
            self.record(position);
        }
    }
    fn record(&mut self, position: usize) {
        let gate = self.entries[position].gate;
        let upto = match &gate.kind {
            GateKind::PiecewiseLinear { knots } => {
                let total = self.same_len_total.entry(knots.len()).or_insert(0);
                *total += 1;
                *total
            }
            _ => 0,
        };
        self.same_len_upto.push(upto);
        if let Some(key) = function_key(gate) {
            self.index.insert(key, position);
        }
    }
    fn push(&mut self, candidate: Candidate<'a>) {
        self.entries.push(candidate);
        self.record(self.entries.len() - 1);
    }
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub(super) fn clear(&mut self) {
        self.rebuild(Vec::new());
    }
    fn entries(&self) -> &[Candidate<'a>] {
        &self.entries
    }
}

fn delta(rgb: Rgb, reference: Rgb) -> [i16; 3] {
    std::array::from_fn(|c| i16::from(rgb[c]) - i16::from(reference[c]))
}
fn payload(gate: &Gate) -> Result<usize, Error> {
    match &gate.kind {
        GateKind::Constant => Ok(0),
        GateKind::Linear { .. } => Ok(3),
        GateKind::PiecewiseLinear { knots } => add(4, mul(knots.len(), 7)?),
        GateKind::Raw { samples } => add(4, mul(samples.len(), 3)?),
    }
}
fn definition(gate: &Gate) -> Result<usize, Error> {
    match &gate.kind {
        GateKind::Linear { .. } => Ok(7),
        GateKind::PiecewiseLinear { knots } => add(5, mul(knots.len(), 10)?),
        _ => Err(Error::Invalid("nonfunction dictionary entry")),
    }
}
#[cfg(test)]
fn equal(a: &Gate, b: &Gate, work: &mut Work) -> Result<bool, Error> {
    work.charge(1)?;
    match (&a.kind, &b.kind) {
        (GateKind::Linear { end: a_end }, GateKind::Linear { end: b_end }) => {
            Ok(delta(*a_end, a.reference) == delta(*b_end, b.reference))
        }
        (
            GateKind::PiecewiseLinear { knots: a_knots },
            GateKind::PiecewiseLinear { knots: b_knots },
        ) => {
            if a_knots.len() != b_knots.len() {
                return Ok(false);
            }
            work.charge(a_knots.len())?;
            Ok(a_knots.iter().zip(b_knots).all(|((at, ac), (bt, bc))| {
                at == bt && delta(*ac, a.reference) == delta(*bc, b.reference)
            }))
        }
        _ => Ok(false),
    }
}
/// Position of the entry equal to `gate`, as the first match of an ordered
/// `equal` scan, charging that scan's work.
pub(super) fn find(
    gate: &Gate,
    dictionary: &Dictionary<'_>,
    work: &mut Work,
) -> Result<Option<usize>, Error> {
    let Some(key) = function_key(gate) else {
        return Ok(None);
    };
    let knots = match &gate.kind {
        GateKind::PiecewiseLinear { knots } => knots.len(),
        _ => 0,
    };
    let (compared, same_len, found) = match dictionary.index.get(&key) {
        Some(&position) => (
            position + 1,
            dictionary.same_len_upto[position],
            Some(position),
        ),
        None => (
            dictionary.len(),
            dictionary.same_len_total.get(&knots).copied().unwrap_or(0),
            None,
        ),
    };
    let same_len = if knots == 0 { 0 } else { same_len };
    work.charge(add(compared, mul(same_len, knots)?)?)?;
    Ok(found)
}

/// The ordered scan `find` reproduces; kept as the test oracle.
#[cfg(test)]
fn find_by_scan(
    gate: &Gate,
    entries: &[Candidate<'_>],
    work: &mut Work,
) -> Result<Option<usize>, Error> {
    if !matches!(
        gate.kind,
        GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
    ) {
        return Ok(None);
    }
    for (i, entry) in entries.iter().enumerate() {
        if equal(gate, entry.gate, work)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Collect up to `capacity` distinct function gates, then drop entries that
/// do not recover their own definition cost.
pub(super) fn gather<'a>(
    dictionary: &mut Dictionary<'a>,
    scene: &'a Scene,
    capacity: usize,
    work: &mut Work,
) -> Result<(), Error> {
    for gate in scene.field.pixels.iter().flatten() {
        if !matches!(
            gate.kind,
            GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
        ) {
            continue;
        }
        if let Some(i) = find(gate, dictionary, work)? {
            dictionary.entries[i].uses = add(dictionary.entries[i].uses, 1)?;
        } else if dictionary.len() < capacity {
            dictionary.push(Candidate { gate, uses: 1 });
        }
    }
    // Each retained entry independently recovers its definition cost; the
    // survivors keep their order.
    let mut entries = std::mem::take(&mut dictionary.entries);
    let mut keep = Vec::with_capacity(entries.len());
    for candidate in &entries {
        keep.push(
            mul(candidate.uses, payload(candidate.gate)?.saturating_sub(2))?
                > definition(candidate.gate)?,
        );
    }
    let mut flags = keep.into_iter();
    entries.retain(|_| flags.next().unwrap_or(false));
    dictionary.rebuild(entries);
    Ok(())
}

/// Price the plain v1 layout and the dictionary's whole-file savings; clear
/// the dictionary unless it wins overall. Returns `(plain, savings,
/// definitions)` for the retained dictionary.
pub(super) fn settle(
    scene: &Scene,
    entries: &mut Dictionary<'_>,
    work: &mut Work,
) -> Result<(usize, usize, usize), Error> {
    let mut plain = HEADER_BYTES + 4;
    let mut savings = 0;
    for pixel in &scene.field.pixels {
        plain = add(plain, 4)?;
        for gate in pixel {
            plain = add(plain, add(12, payload(gate)?)?)?;
            if find(gate, entries, work)?.is_some() {
                savings = add(savings, payload(gate)? - 2)?;
            }
        }
    }
    let definitions = entries
        .entries()
        .iter()
        .try_fold(0, |n, e| add(n, definition(e.gate)?))?;
    if savings <= definitions {
        entries.clear();
        savings = 0;
    }
    let definitions = if entries.is_empty() { 0 } else { definitions };
    Ok((plain, savings, definitions))
}

/// Write the entry count and each reference-relative template.
pub(super) fn write_entries(output: &mut Vec<u8>, entries: &Dictionary<'_>) -> Result<(), Error> {
    output.extend_from_slice(&count(entries.len())?.to_le_bytes());
    for entry in entries.entries() {
        match &entry.gate.kind {
            GateKind::Linear { end } => {
                output.push(1);
                for d in delta(*end, entry.gate.reference) {
                    output.extend_from_slice(&d.to_le_bytes());
                }
            }
            GateKind::PiecewiseLinear { knots } => {
                output.push(2);
                output.extend_from_slice(&count(knots.len())?.to_le_bytes());
                for (offset, rgb) in knots {
                    output.extend_from_slice(&offset.to_le_bytes());
                    for d in delta(*rgb, entry.gate.reference) {
                        output.extend_from_slice(&d.to_le_bytes());
                    }
                }
            }
            _ => return Err(Error::Invalid("dictionary planner")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(reference: Rgb, kind: GateKind) -> Gate {
        Gate {
            start: 0,
            end: 9,
            reference,
            kind,
        }
    }

    /// The indexed lookup returns the ordered scan's position and charges
    /// exactly the scan's work, for hits, misses and every gate kind.
    #[test]
    fn indexed_find_matches_ordered_scan_and_its_work() {
        let mut state = 0x9e37_79b9_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let mut pool = Vec::new();
        for _ in 0..4000 {
            let reference = [next() as u8 % 4, 7, next() as u8 % 3];
            let kind = match next() % 4 {
                0 => GateKind::Constant,
                1 => GateKind::Linear {
                    end: [next() as u8 % 4, 9, 1],
                },
                2 => {
                    let mut knots = vec![(0, reference)];
                    for offset in 1..(2 + next() % 3) {
                        knots.push((offset, [next() as u8 % 3, 2, 2]));
                    }
                    GateKind::PiecewiseLinear { knots }
                }
                _ => GateKind::Raw {
                    samples: vec![reference],
                },
            };
            pool.push(gate(reference, kind));
        }
        // Distinct entries, as `gather` builds them.
        let mut entries: Vec<Candidate<'_>> = Vec::new();
        for g in &pool {
            let mut scratch = Work {
                used: 0,
                limit: usize::MAX,
            };
            if function_key(g).is_some()
                && find_by_scan(g, &entries, &mut scratch).unwrap().is_none()
            {
                entries.push(Candidate { gate: g, uses: 1 });
            }
            if entries.len() == 300 {
                break;
            }
        }
        let dictionary = Dictionary::new(entries.clone());
        for g in &pool {
            let mut scan = Work {
                used: 0,
                limit: usize::MAX,
            };
            let mut indexed = Work {
                used: 0,
                limit: usize::MAX,
            };
            assert_eq!(
                find(g, &dictionary, &mut indexed).unwrap(),
                find_by_scan(g, &entries, &mut scan).unwrap()
            );
            assert_eq!(indexed.used, scan.used);
        }
        // Exhausted budgets fail in both.
        for g in &pool {
            let mut scan = Work { used: 0, limit: 5 };
            let mut indexed = Work { used: 0, limit: 5 };
            assert_eq!(
                find(g, &dictionary, &mut indexed).is_err(),
                find_by_scan(g, &entries, &mut scan).is_err()
            );
        }
    }
}
