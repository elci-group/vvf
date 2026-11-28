// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-nine scalar properties mapped to an opaque RGB8 frame partition.
use crate::properties::{
    BreakRule, DefinitionValue, PropertyDefinition, PropertyLimits, PropertyRuntime, Scope,
};
use crate::{Error, Limits};
use std::mem::size_of;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyPatch {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub scope: u64,
    pub keys: [u64; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyVideo {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
    pub scopes: Vec<Scope>,
    pub definitions: Vec<PropertyDefinition>,
    pub breaks: Vec<BreakRule>,
    pub patches: Vec<PropertyPatch>,
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("property video size"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("property video size"))
}
fn bound(n: usize, limit: usize) -> Result<(), Error> {
    if n > limit {
        Err(Error::Limit("property video resources"))
    } else {
        Ok(())
    }
}
fn charge(work: &mut usize, n: usize, limits: &Limits) -> Result<(), Error> {
    *work = add(*work, n)?;
    bound(*work, limits.max_work)
}

impl PropertyVideo {
    /// Heap residency, including spare capacity owned by caller-provided data.
    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        let mut bytes = add(
            mul(self.scopes.capacity(), size_of::<Scope>())?,
            mul(self.definitions.capacity(), size_of::<PropertyDefinition>())?,
        )?;
        bytes = add(
            bytes,
            add(
                mul(self.breaks.capacity(), size_of::<BreakRule>())?,
                mul(self.patches.capacity(), size_of::<PropertyPatch>())?,
            )?,
        )?;
        for definition in &self.definitions {
            if let DefinitionValue::Curve(knots) = &definition.value {
                bytes = add(bytes, mul(knots.capacity(), size_of::<(u64, i64)>())?)?;
            }
        }
        Ok(bytes)
    }

    pub fn pixel_count(&self, limits: &Limits) -> Result<usize, Error> {
        if self.width == 0
            || self.height == 0
            || self.frame_count == 0
            || self.timebase_num == 0
            || self.timebase_den == 0
        {
            return Err(Error::Invalid("property video header"));
        }
        bound(self.width as usize, limits.max_width)?;
        bound(self.height as usize, limits.max_height)?;
        bound(self.frame_count as usize, limits.max_frames)?;
        let pixels = mul(self.width as usize, self.height as usize)?;
        bound(pixels, limits.max_pixels)?;
        Ok(pixels)
    }

    /// Validate the partition and prepare a separately owned deterministic
    /// runtime. Work is cumulative across builder calls; source, copied state
    /// and coverage scratch share one conservative peak allocation envelope.
    pub fn runtime(&self, limits: &Limits) -> Result<PropertyRuntime, Error> {
        let pixels = self.pixel_count(limits)?;
        bound(self.scopes.len(), limits.max_dictionary_entries.min(65_536))?;
        bound(self.definitions.len(), limits.max_gates.min(1_000_000))?;
        bound(self.breaks.len(), limits.max_gates.min(1_000_000))?;
        bound(
            self.patches.len(),
            limits.max_dictionary_entries.min(65_536),
        )?;
        if self.scopes.is_empty() || self.patches.is_empty() {
            return Err(Error::Invalid("empty property video"));
        }
        let mut work = 0;
        charge(
            &mut work,
            add(
                add(self.scopes.len(), self.definitions.len())?,
                add(self.breaks.len(), self.patches.len())?,
            )?,
            limits,
        )?;
        let mut knots = 0;
        for definition in &self.definitions {
            if let DefinitionValue::Curve(values) = &definition.value {
                knots = add(knots, values.len())?;
            }
        }
        bound(knots, limits.max_knots.min(1_000_000))?;
        let source = self.allocation_bytes()?;
        bound(add(mul(source, 2)?, pixels)?, limits.max_output_bytes)?;
        let property_limits = PropertyLimits {
            max_scopes: limits.max_dictionary_entries.min(65_536),
            max_definitions: limits.max_gates.min(1_000_000),
            max_breaks: limits.max_gates.min(1_000_000),
            max_knots: limits.max_knots.min(1_000_000),
            max_scope_depth: 64,
            max_bytes: limits.max_output_bytes.saturating_sub(add(source, pixels)?),
            max_work: limits.max_work,
        };
        let mut runtime = PropertyRuntime::new();
        for (index, scope) in self.scopes.iter().enumerate() {
            if scope.lifetime.end > u64::from(self.frame_count) {
                return Err(Error::Invalid("scope outside property timeline"));
            }
            let units = add(mul(index, property_limits.max_scope_depth + 3)?, 4)?;
            charge(&mut work, units, limits)?;
            runtime.add_scope(
                *scope,
                &PropertyLimits {
                    max_work: units,
                    ..property_limits
                },
            )?;
        }
        for (index, definition) in self.definitions.iter().enumerate() {
            let count = match &definition.value {
                DefinitionValue::Curve(k) => k.len(),
                _ => 0,
            };
            let units = add(add(index, self.scopes.len())?, add(mul(count, 2)?, 8)?)?;
            charge(&mut work, units, limits)?;
            let value = match &definition.value {
                DefinitionValue::Curve(k) => {
                    let mut copied = Vec::new();
                    copied
                        .try_reserve_exact(k.len())
                        .map_err(|_| Error::Limit("property curve allocation"))?;
                    copied.extend_from_slice(k);
                    DefinitionValue::Curve(copied)
                }
                other => other.clone(),
            };
            runtime.define(
                PropertyDefinition {
                    id: definition.id,
                    scope: definition.scope,
                    key: definition.key,
                    validity: definition.validity,
                    precedence: definition.precedence,
                    value,
                },
                &PropertyLimits {
                    max_work: units,
                    ..property_limits
                },
            )?;
        }
        for (index, rule) in self.breaks.iter().enumerate() {
            let units = add(add(index, self.scopes.len())?, 4)?;
            charge(&mut work, units, limits)?;
            runtime.add_break(
                rule.clone(),
                &PropertyLimits {
                    max_work: units,
                    ..property_limits
                },
            )?;
        }
        charge(&mut work, pixels, limits)?;
        let mut covered = Vec::new();
        covered
            .try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("property coverage allocation"))?;
        covered.resize(pixels, false);
        let mut previous = None;
        for patch in &self.patches {
            charge(&mut work, self.scopes.len(), limits)?;
            let scope = self
                .scopes
                .iter()
                .find(|s| s.id == patch.scope)
                .ok_or(Error::Invalid("patch scope"))?;
            if scope.lifetime.start != 0 || scope.lifetime.end != u64::from(self.frame_count) {
                return Err(Error::Invalid("patch scope lifetime"));
            }
            let right = patch
                .x
                .checked_add(patch.width)
                .ok_or(Error::Limit("patch bounds"))?;
            let bottom = patch
                .y
                .checked_add(patch.height)
                .ok_or(Error::Limit("patch bounds"))?;
            if patch.width == 0 || patch.height == 0 || right > self.width || bottom > self.height {
                return Err(Error::Invalid("property patch bounds"));
            }
            let first = add(
                mul(patch.y as usize, self.width as usize)?,
                patch.x as usize,
            )?;
            if previous.is_some_and(|p| first <= p) {
                return Err(Error::Invalid("property patch order"));
            }
            previous = Some(first);
            charge(
                &mut work,
                mul(patch.width as usize, patch.height as usize)?,
                limits,
            )?;
            for y in patch.y..bottom {
                for x in patch.x..right {
                    let index = y as usize * self.width as usize + x as usize;
                    if covered[index] {
                        return Err(Error::Invalid("property patch overlap"));
                    }
                    covered[index] = true;
                }
            }
        }
        charge(&mut work, pixels, limits)?;
        if covered.iter().any(|v| !v) {
            return Err(Error::Invalid("property patch coverage"));
        }
        Ok(runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::{BreakOperation, Interval, PropertyState};

    fn fixture() -> PropertyVideo {
        let span = Interval::new(0, 3).unwrap();
        PropertyVideo {
            width: 2,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 3,
            scopes: vec![
                Scope {
                    id: 0,
                    parent: None,
                    lifetime: span,
                },
                Scope {
                    id: 1,
                    parent: Some(0),
                    lifetime: span,
                },
            ],
            definitions: (0..3)
                .map(|key| PropertyDefinition {
                    id: key,
                    scope: 0,
                    key,
                    validity: span,
                    precedence: 0,
                    value: DefinitionValue::Constant(10 + key as i64),
                })
                .collect(),
            breaks: vec![BreakRule {
                id: 0,
                scope: 1,
                key: 0,
                validity: Interval::new(1, 2).unwrap(),
                precedence: 0,
                operation: BreakOperation::Add(5),
            }],
            patches: vec![
                PropertyPatch {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                    scope: 0,
                    keys: [0, 1, 2],
                },
                PropertyPatch {
                    x: 1,
                    y: 0,
                    width: 1,
                    height: 1,
                    scope: 1,
                    keys: [0, 1, 2],
                },
            ],
        }
    }

    #[test]
    fn prepared_runtime_preserves_inheritance_break_expiry_and_counted_work() {
        let video = fixture();
        let runtime = video.runtime(&Limits::default()).unwrap();
        let limits = PropertyLimits::default();
        assert_eq!(
            runtime.resolve(1, 0, 0, &limits).unwrap(),
            PropertyState::Value(10)
        );
        let (value, work) = runtime.resolve_counted(1, 0, 1, &limits).unwrap();
        assert_eq!(value, PropertyState::Value(15));
        assert!(runtime
            .resolve_counted(
                1,
                0,
                1,
                &PropertyLimits {
                    max_work: work - 1,
                    ..limits
                }
            )
            .is_err());
        assert_eq!(
            runtime.resolve(1, 0, 2, &limits).unwrap(),
            PropertyState::Value(10)
        );
    }

    #[test]
    fn patch_partition_lifetimes_and_aggregate_build_budgets_are_checked() {
        let video = fixture();
        let mut overlap = video.clone();
        overlap.patches[1].x = 0;
        assert!(overlap.runtime(&Limits::default()).is_err());
        let mut gap = video.clone();
        gap.patches.pop();
        assert!(gap.runtime(&Limits::default()).is_err());
        let mut expired = video.clone();
        expired.scopes[1].lifetime.start = 1;
        assert!(expired.runtime(&Limits::default()).is_err());
        for limits in [
            Limits {
                max_output_bytes: 1,
                ..Limits::default()
            },
            Limits {
                max_work: 1,
                ..Limits::default()
            },
            Limits {
                max_dictionary_entries: 1,
                ..Limits::default()
            },
        ] {
            assert!(video.runtime(&limits).is_err());
        }
    }
}
