// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded runtime for persistent scalar properties.
//!
//! Times are caller-owned integer ticks. Intervals are half-open. A curve is
//! piecewise linear in raw fixed-point units, clamped to its first and last
//! knot over the definition's validity interval. Interpolation rounds the
//! signed delta to the nearest integer, ties away from zero, before adding
//! the left endpoint. Checked i128 intermediate overflow returns a limit error.
//! No operation replays prior ticks.

use crate::Error;
use std::mem::size_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub start: u64,
    pub end: u64,
}

impl Interval {
    pub fn new(start: u64, end: u64) -> Result<Self, Error> {
        if start >= end {
            return Err(Error::Invalid("empty or reversed property interval"));
        }
        Ok(Self { start, end })
    }

    pub fn contains(self, tick: u64) -> bool {
        self.start <= tick && tick < self.end
    }

    fn validate(self) -> Result<(), Error> {
        if self.start >= self.end {
            Err(Error::Invalid("empty or reversed property interval"))
        } else {
            Ok(())
        }
    }

    fn encloses(self, other: Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub id: u64,
    pub parent: Option<u64>,
    pub lifetime: Interval,
}

/// Stable numeric key for any reconstructable scalar attribute.
pub type PropertyKey = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyState {
    Missing,
    Invalidated,
    Value(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefinitionValue {
    /// A value at every tick in the definition's validity interval.
    Constant(i64),
    /// Absolute-tick knots, sampled with integer linear interpolation.
    Curve(Vec<(u64, i64)>),
    /// Continue resolution at the parent scope.
    Inherit,
    /// Add this raw fixed-point delta to the parent scope's resolved value.
    Differential(i64),
    /// Explicitly stop resolution with an invalidated state.
    Invalidate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyDefinition {
    pub id: u64,
    pub scope: u64,
    pub key: PropertyKey,
    pub validity: Interval,
    /// Higher values win among definitions for the same scope and key.
    pub precedence: i32,
    pub value: DefinitionValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakOperation {
    Replace(i64),
    Add(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakRule {
    pub id: u64,
    pub scope: u64,
    pub key: PropertyKey,
    pub validity: Interval,
    /// Higher values win; ties resolve to the lowest table ordinal, i.e. the
    /// earliest inserted rule.
    pub precedence: i32,
    pub operation: BreakOperation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyLimits {
    pub max_scopes: usize,
    pub max_definitions: usize,
    pub max_breaks: usize,
    pub max_knots: usize,
    pub max_scope_depth: usize,
    /// Maximum scope/definition/rule inspections per build or resolve call.
    pub max_work: usize,
    /// Logical bytes owned by scopes, definitions, breaks, and curve knots.
    pub max_bytes: usize,
}

impl Default for PropertyLimits {
    fn default() -> Self {
        Self {
            max_scopes: 65_536,
            max_definitions: 1_000_000,
            max_breaks: 1_000_000,
            max_knots: 1_000_000,
            max_scope_depth: 256,
            max_work: 2_000_000,
            max_bytes: 128 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PropertyRuntime {
    scopes: Vec<Scope>,
    definitions: Vec<PropertyDefinition>,
    breaks: Vec<BreakRule>,
    knot_count: usize,
    storage_bytes: usize,
}

impl PropertyRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_scope(&mut self, scope: Scope, limits: &PropertyLimits) -> Result<(), Error> {
        scope.lifetime.validate()?;
        check_count(self.scopes.len(), 1, limits.max_scopes, "property scopes")?;
        if limits.max_scope_depth == 0 {
            return Err(Error::Limit("property scope depth"));
        }
        let mut work = 0;
        for s in &self.scopes {
            bump_into(&mut work, limits.max_work)?;
            if s.id == scope.id {
                return Err(Error::Invalid("duplicate property scope ID"));
            }
        }
        if let Some(parent_id) = scope.parent {
            let parent = self
                .find_scope(parent_id, &mut work, limits.max_work)?
                .ok_or(Error::Invalid("unknown parent scope"))?;
            if !parent.lifetime.encloses(scope.lifetime) {
                return Err(Error::Invalid("child scope exceeds parent lifetime"));
            }
            let mut depth = 1usize;
            let mut cursor = Some(parent_id);
            while let Some(id) = cursor {
                if depth >= limits.max_scope_depth {
                    return Err(Error::Limit("property scope depth"));
                }
                let ancestor = self
                    .find_scope(id, &mut work, limits.max_work)?
                    .ok_or(Error::Invalid("broken scope hierarchy"))?;
                cursor = ancestor.parent;
                depth = depth
                    .checked_add(1)
                    .ok_or(Error::Limit("property scope depth"))?;
            }
        }
        let growth = reserved_growth::<Scope>(self.scopes.len(), self.scopes.capacity())?;
        self.check_storage(growth, limits)?;
        let old_capacity = self.scopes.capacity();
        self.scopes
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("property allocation"))?;
        let reserved = self
            .scopes
            .capacity()
            .saturating_sub(old_capacity)
            .checked_mul(size_of::<Scope>())
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.storage_bytes = self
            .storage_bytes
            .checked_add(reserved)
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.scopes.push(scope);
        Ok(())
    }

    /// Add a new definition. Redefinition is expressed by a new ID and an
    /// explicit validity interval/precedence, so direct seeks are deterministic.
    pub fn define(
        &mut self,
        definition: PropertyDefinition,
        limits: &PropertyLimits,
    ) -> Result<(), Error> {
        definition.validity.validate()?;
        check_count(
            self.definitions.len(),
            1,
            limits.max_definitions,
            "property definitions",
        )?;
        let mut work = 0;
        for d in &self.definitions {
            bump_into(&mut work, limits.max_work)?;
            if d.id == definition.id {
                return Err(Error::Invalid("duplicate property definition ID"));
            }
        }
        let scope = self
            .find_scope(definition.scope, &mut work, limits.max_work)?
            .ok_or(Error::Invalid("unknown definition scope"))?;
        if !scope.lifetime.encloses(definition.validity) {
            return Err(Error::Invalid("definition exceeds scope lifetime"));
        }
        let added_knots = match &definition.value {
            DefinitionValue::Curve(knots) => {
                check_count(
                    self.knot_count,
                    knots.len(),
                    limits.max_knots,
                    "property knots",
                )?;
                if knots.is_empty() {
                    return Err(Error::Invalid("property curve knots"));
                }
                for (index, knot) in knots.iter().enumerate() {
                    work = bump(work, limits.max_work)?;
                    if index > 0 && knots[index - 1].0 >= knot.0 {
                        return Err(Error::Invalid("property curve knots"));
                    }
                }
                if knots[0].0 < definition.validity.start
                    || knots[knots.len() - 1].0 >= definition.validity.end
                {
                    return Err(Error::Invalid("property curve outside validity"));
                }
                knots.len()
            }
            _ => 0,
        };
        check_count(
            self.knot_count,
            added_knots,
            limits.max_knots,
            "property knots",
        )?;
        let knot_capacity = match &definition.value {
            DefinitionValue::Curve(knots) => knots.capacity(),
            _ => 0,
        };
        let knot_bytes = knot_capacity
            .checked_mul(size_of::<(u64, i64)>())
            .ok_or(Error::Limit("property bytes overflow"))?;
        let growth = reserved_growth::<PropertyDefinition>(
            self.definitions.len(),
            self.definitions.capacity(),
        )?;
        self.check_storage(
            growth
                .checked_add(knot_bytes)
                .ok_or(Error::Limit("property bytes overflow"))?,
            limits,
        )?;
        let old_capacity = self.definitions.capacity();
        self.definitions
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("property allocation"))?;
        let reserved = self
            .definitions
            .capacity()
            .saturating_sub(old_capacity)
            .checked_mul(size_of::<PropertyDefinition>())
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.storage_bytes = self
            .storage_bytes
            .checked_add(reserved)
            .and_then(|n| n.checked_add(knot_bytes))
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.knot_count += added_knots;
        self.definitions.push(definition);
        Ok(())
    }

    pub fn add_break(&mut self, rule: BreakRule, limits: &PropertyLimits) -> Result<(), Error> {
        rule.validity.validate()?;
        check_count(self.breaks.len(), 1, limits.max_breaks, "property breaks")?;
        let mut work = 0;
        for b in &self.breaks {
            bump_into(&mut work, limits.max_work)?;
            if b.id == rule.id {
                return Err(Error::Invalid("duplicate property break ID"));
            }
        }
        let scope = self
            .find_scope(rule.scope, &mut work, limits.max_work)?
            .ok_or(Error::Invalid("unknown break scope"))?;
        if !scope.lifetime.encloses(rule.validity) {
            return Err(Error::Invalid("break exceeds scope lifetime"));
        }
        let growth = reserved_growth::<BreakRule>(self.breaks.len(), self.breaks.capacity())?;
        self.check_storage(growth, limits)?;
        let old_capacity = self.breaks.capacity();
        self.breaks
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("property allocation"))?;
        let reserved = self
            .breaks
            .capacity()
            .saturating_sub(old_capacity)
            .checked_mul(size_of::<BreakRule>())
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.storage_bytes = self
            .storage_bytes
            .checked_add(reserved)
            .ok_or(Error::Limit("property bytes overflow"))?;
        self.breaks.push(rule);
        Ok(())
    }

    /// Resolve at an arbitrary tick. The nearest scope with a valid definition
    /// wins; within that scope precedence descends, then the earliest table
    /// record wins. Differential values compose from parent to child on the
    /// base. Exactly one break is selected in the nearest applicable scope
    /// along the requested ancestry, then applied to that final value.
    /// A replacement may supply a missing value; explicit invalidation blocks
    /// both replacement and additive breaks until a valid definition resumes.
    pub fn resolve(
        &self,
        scope_id: u64,
        key: PropertyKey,
        tick: u64,
        limits: &PropertyLimits,
    ) -> Result<PropertyState, Error> {
        self.resolve_counted(scope_id, key, tick, limits)
            .map(|(state, _)| state)
    }

    /// Owned heap residency used by callers sharing a resource envelope.
    pub fn allocation_bytes(&self) -> usize {
        self.storage_bytes
    }

    /// Resolve with the actual inspection count for cumulative frame budgets.
    pub fn resolve_counted(
        &self,
        scope_id: u64,
        key: PropertyKey,
        tick: u64,
        limits: &PropertyLimits,
    ) -> Result<(PropertyState, usize), Error> {
        let mut work = 0usize;
        if self.storage_bytes > limits.max_bytes {
            return Err(Error::Limit("property bytes"));
        }
        if !self
            .find_scope(scope_id, &mut work, limits.max_work)?
            .ok_or(Error::Invalid("unknown resolve scope"))?
            .lifetime
            .contains(tick)
        {
            return Ok((PropertyState::Missing, work));
        }
        let base = self.resolve_base(scope_id, key, tick, limits, &mut work)?;

        // A matching break is sought from the requested scope outward. Expired
        // rules are ignored, so the base value resumes immediately at `end`.
        let mut cursor = Some(scope_id);
        let mut operation: Option<&BreakRule> = None;
        let mut depth = 0usize;
        while let Some(id) = cursor {
            depth = depth
                .checked_add(1)
                .ok_or(Error::Limit("property scope depth"))?;
            if depth > limits.max_scope_depth {
                return Err(Error::Limit("property scope depth"));
            }
            work = bump(work, limits.max_work)?;
            let scope = self
                .find_scope(id, &mut work, limits.max_work)?
                .ok_or(Error::Invalid("broken scope hierarchy"))?;
            cursor = scope.parent;
            if !scope.lifetime.contains(tick) {
                continue;
            }
            for rule in &self.breaks {
                work = bump(work, limits.max_work)?;
                if rule.scope == id
                    && rule.key == key
                    && rule.validity.contains(tick)
                    && match operation {
                        None => true,
                        // Equal precedence keeps the earliest table ordinal,
                        // matching the reference tie-break rule.
                        Some(best) => rule.precedence > best.precedence,
                    }
                {
                    operation = Some(rule);
                }
            }
            if operation.is_some() {
                break;
            }
        }
        let result = match (base, operation.map(|r| r.operation)) {
            (PropertyState::Value(_), Some(BreakOperation::Replace(replacement))) => {
                Ok(PropertyState::Value(replacement))
            }
            (PropertyState::Value(value), Some(BreakOperation::Add(delta))) => {
                Ok(PropertyState::Value(
                    value
                        .checked_add(delta)
                        .ok_or(Error::Limit("property break overflow"))?,
                ))
            }
            (PropertyState::Missing, Some(BreakOperation::Replace(replacement))) => {
                Ok(PropertyState::Value(replacement))
            }
            (state, _) => Ok(state),
        };
        result.map(|state| (state, work))
    }

    fn resolve_base(
        &self,
        start: u64,
        key: PropertyKey,
        tick: u64,
        limits: &PropertyLimits,
        work: &mut usize,
    ) -> Result<PropertyState, Error> {
        let mut deltas = Vec::new();
        let mut cursor = Some(start);
        let mut depth = 0usize;
        let mut result = PropertyState::Missing;
        while let Some(id) = cursor {
            depth = depth
                .checked_add(1)
                .ok_or(Error::Limit("property scope depth"))?;
            if depth > limits.max_scope_depth {
                return Err(Error::Limit("property scope depth"));
            }
            let scope = self
                .find_scope(id, work, limits.max_work)?
                .ok_or(Error::Invalid("broken scope hierarchy"))?;
            *work = bump(*work, limits.max_work)?;
            cursor = scope.parent;
            let mut selected: Option<&PropertyDefinition> = None;
            for definition in &self.definitions {
                *work = bump(*work, limits.max_work)?;
                if definition.scope == id
                    && definition.key == key
                    && definition.validity.contains(tick)
                    && match selected {
                        None => true,
                        // Equal precedence keeps the earliest table ordinal,
                        // matching the reference tie-break rule.
                        Some(best) => definition.precedence > best.precedence,
                    }
                {
                    selected = Some(definition);
                }
            }
            if let Some(definition) = selected {
                match &definition.value {
                    DefinitionValue::Constant(value) => {
                        result = PropertyState::Value(*value);
                        break;
                    }
                    DefinitionValue::Curve(knots) => {
                        result =
                            PropertyState::Value(sample_curve(knots, tick, work, limits.max_work)?);
                        break;
                    }
                    DefinitionValue::Invalidate => {
                        result = PropertyState::Invalidated;
                        break;
                    }
                    DefinitionValue::Inherit => (),
                    DefinitionValue::Differential(delta) => {
                        if deltas.len() >= limits.max_scope_depth {
                            return Err(Error::Limit("property temporary bytes"));
                        }
                        let scratch_bytes = deltas
                            .capacity()
                            .max(deltas.len() + 1)
                            .checked_mul(size_of::<i64>())
                            .ok_or(Error::Limit("property bytes overflow"))?;
                        self.check_storage(scratch_bytes, limits)?;
                        deltas
                            .try_reserve_exact(1)
                            .map_err(|_| Error::Limit("property allocation"))?;
                        deltas.push(*delta);
                    }
                }
            }
        }
        if let PropertyState::Value(mut value) = result {
            for delta in deltas.into_iter().rev() {
                *work = bump(*work, limits.max_work)?;
                value = value
                    .checked_add(delta)
                    .ok_or(Error::Limit("property differential overflow"))?;
            }
            Ok(PropertyState::Value(value))
        } else {
            Ok(result)
        }
    }

    fn find_scope<'a>(
        &'a self,
        id: u64,
        work: &mut usize,
        limit: usize,
    ) -> Result<Option<&'a Scope>, Error> {
        for scope in &self.scopes {
            bump_into(work, limit)?;
            if scope.id == id {
                return Ok(Some(scope));
            }
        }
        Ok(None)
    }

    fn check_storage(&self, added: usize, limits: &PropertyLimits) -> Result<(), Error> {
        let total = self
            .storage_bytes
            .checked_add(added)
            .ok_or(Error::Limit("property bytes overflow"))?;
        if total > limits.max_bytes {
            Err(Error::Limit("property bytes"))
        } else {
            Ok(())
        }
    }
}

fn reserved_growth<T>(len: usize, capacity: usize) -> Result<usize, Error> {
    if len < capacity {
        Ok(0)
    } else {
        size_of::<T>()
            .checked_mul(1)
            .ok_or(Error::Limit("property bytes overflow"))
    }
}

fn check_count(current: usize, add: usize, limit: usize, name: &'static str) -> Result<(), Error> {
    let total = current
        .checked_add(add)
        .ok_or(Error::Limit("property count overflow"))?;
    if total > limit {
        Err(Error::Limit(name))
    } else {
        Ok(())
    }
}

fn bump(work: usize, limit: usize) -> Result<usize, Error> {
    let next = work
        .checked_add(1)
        .ok_or(Error::Limit("property work overflow"))?;
    if next > limit {
        Err(Error::Limit("property work"))
    } else {
        Ok(next)
    }
}

fn bump_into(work: &mut usize, limit: usize) -> Result<(), Error> {
    *work = bump(*work, limit)?;
    Ok(())
}

fn sample_curve(
    knots: &[(u64, i64)],
    tick: u64,
    work: &mut usize,
    limit: usize,
) -> Result<i64, Error> {
    let mut steps = 0usize;
    // partition_point can inspect ceil(log2(n + 1)) positions.
    let mut width = knots
        .len()
        .checked_add(1)
        .ok_or(Error::Limit("property work overflow"))?;
    while width > 1 {
        steps += 1;
        width = width.div_ceil(2);
    }
    for _ in 0..steps {
        bump_into(work, limit)?;
    }
    if tick <= knots[0].0 {
        return Ok(knots[0].1);
    }
    let insertion = knots.partition_point(|knot| knot.0 <= tick);
    if insertion == knots.len() {
        return Ok(knots[knots.len() - 1].1);
    }
    let (left_tick, left_value) = knots[insertion - 1];
    let (right_tick, right_value) = knots[insertion];
    let delta = i128::from(right_value)
        .checked_sub(i128::from(left_value))
        .ok_or(Error::Limit("property curve overflow"))?;
    let offset = i128::from(tick - left_tick);
    let span = i128::from(right_tick - left_tick);
    let numerator = delta
        .checked_mul(offset)
        .ok_or(Error::Limit("property curve overflow"))?;
    let half = span / 2;
    let rounded = if numerator >= 0 {
        numerator
            .checked_add(half)
            .ok_or(Error::Limit("property curve overflow"))?
            / span
    } else {
        numerator
            .checked_neg()
            .and_then(|n| n.checked_add(half))
            .ok_or(Error::Limit("property curve overflow"))?
            / span
    }
    .checked_mul(if numerator < 0 { -1 } else { 1 })
    .ok_or(Error::Limit("property curve overflow"))?;
    let result = i128::from(left_value)
        .checked_add(rounded)
        .ok_or(Error::Limit("property curve overflow"))?;
    i64::try_from(result).map_err(|_| Error::Limit("property curve overflow"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval(start: u64, end: u64) -> Interval {
        Interval::new(start, end).unwrap()
    }
    fn limits() -> PropertyLimits {
        PropertyLimits::default()
    }
    fn runtime() -> PropertyRuntime {
        let mut runtime = PropertyRuntime::new();
        runtime
            .add_scope(
                Scope {
                    id: 1,
                    parent: None,
                    lifetime: interval(0, 100),
                },
                &limits(),
            )
            .unwrap();
        runtime
            .add_scope(
                Scope {
                    id: 2,
                    parent: Some(1),
                    lifetime: interval(10, 80),
                },
                &limits(),
            )
            .unwrap();
        runtime
    }
    fn define(
        rt: &mut PropertyRuntime,
        id: u64,
        scope: u64,
        value: DefinitionValue,
        start: u64,
        end: u64,
        precedence: i32,
    ) {
        rt.define(
            PropertyDefinition {
                id,
                scope,
                key: 7,
                validity: interval(start, end),
                precedence,
                value,
            },
            &limits(),
        )
        .unwrap();
    }
    fn resolve(rt: &PropertyRuntime, scope: u64, tick: u64) -> PropertyState {
        rt.resolve(scope, 7, tick, &limits()).unwrap()
    }

    #[test]
    fn inherits_and_respects_scope_and_definition_termination() {
        let mut rt = runtime();
        define(&mut rt, 1, 1, DefinitionValue::Constant(12), 0, 100, 0);
        assert_eq!(resolve(&rt, 2, 10), PropertyState::Value(12));
        define(&mut rt, 2, 2, DefinitionValue::Constant(40), 20, 30, 0);
        assert_eq!(resolve(&rt, 2, 20), PropertyState::Value(40));
        assert_eq!(resolve(&rt, 2, 30), PropertyState::Value(12));
        assert_eq!(rt.resolve(2, 7, 80, &limits()), Ok(PropertyState::Missing));
    }

    #[test]
    fn curve_seek_redefinition_and_signed_rounding_are_direct() {
        let mut rt = runtime();
        define(
            &mut rt,
            1,
            1,
            DefinitionValue::Curve(vec![(0, -4), (10, 1)]),
            0,
            20,
            0,
        );
        define(&mut rt, 2, 1, DefinitionValue::Constant(99), 10, 15, 1);
        assert_eq!(resolve(&rt, 1, 5), PropertyState::Value(-1)); // -4 + round(2.5), ties away from zero
        assert_eq!(resolve(&rt, 1, 12), PropertyState::Value(99));
        assert_eq!(resolve(&rt, 1, 18), PropertyState::Value(1)); // curve clamps after its last knot
    }

    #[test]
    fn missing_invalidation_and_differential_are_distinct() {
        let mut rt = runtime();
        assert_eq!(resolve(&rt, 2, 12), PropertyState::Missing);
        define(&mut rt, 1, 1, DefinitionValue::Constant(0), 0, 100, 0);
        define(&mut rt, 2, 2, DefinitionValue::Differential(-3), 10, 80, 0);
        assert_eq!(resolve(&rt, 2, 12), PropertyState::Value(-3));
        define(&mut rt, 3, 2, DefinitionValue::Invalidate, 20, 25, 1);
        assert_eq!(resolve(&rt, 2, 22), PropertyState::Invalidated);
        assert_eq!(resolve(&rt, 2, 25), PropertyState::Value(-3));
    }

    #[test]
    fn break_overlap_priority_and_expiry_resume_base() {
        let mut rt = runtime();
        define(&mut rt, 1, 1, DefinitionValue::Constant(10), 0, 100, 0);
        rt.add_break(
            BreakRule {
                id: 9,
                scope: 2,
                key: 7,
                validity: interval(20, 40),
                precedence: 1,
                operation: BreakOperation::Add(2),
            },
            &limits(),
        )
        .unwrap();
        // Equal precedence keeps the earliest table ordinal: rule 3 wins over
        // the later-inserted rule 1 even though 1 has the lower ID.
        rt.add_break(
            BreakRule {
                id: 3,
                scope: 2,
                key: 7,
                validity: interval(25, 35),
                precedence: 2,
                operation: BreakOperation::Replace(50),
            },
            &limits(),
        )
        .unwrap();
        rt.add_break(
            BreakRule {
                id: 1,
                scope: 2,
                key: 7,
                validity: interval(25, 35),
                precedence: 2,
                operation: BreakOperation::Replace(60),
            },
            &limits(),
        )
        .unwrap();
        assert_eq!(resolve(&rt, 2, 24), PropertyState::Value(12));
        assert_eq!(resolve(&rt, 2, 30), PropertyState::Value(50));
        assert_eq!(resolve(&rt, 2, 35), PropertyState::Value(12));
        assert_eq!(resolve(&rt, 2, 40), PropertyState::Value(10));
    }

    #[test]
    fn definition_ties_keep_the_earliest_table_record() {
        let mut rt = runtime();
        // Same scope, same key, same validity, same precedence; the
        // earlier-inserted definition wins despite the higher ID.
        define(&mut rt, 5, 1, DefinitionValue::Constant(30), 0, 100, 1);
        define(&mut rt, 2, 1, DefinitionValue::Constant(70), 0, 100, 1);
        assert_eq!(resolve(&rt, 2, 12), PropertyState::Value(30));
    }

    #[test]
    fn ancestor_break_is_applied_once_after_child_differential() {
        let mut rt = runtime();
        define(&mut rt, 1, 1, DefinitionValue::Constant(10), 0, 100, 0);
        define(&mut rt, 2, 2, DefinitionValue::Differential(2), 10, 80, 0);
        rt.add_break(
            BreakRule {
                id: 1,
                scope: 1,
                key: 7,
                validity: interval(20, 40),
                precedence: 0,
                operation: BreakOperation::Add(5),
            },
            &limits(),
        )
        .unwrap();
        assert_eq!(resolve(&rt, 2, 30), PropertyState::Value(17));
        assert_eq!(resolve(&rt, 2, 40), PropertyState::Value(12));
    }

    #[test]
    fn rejects_bad_hierarchy_knots_and_checked_overflow() {
        let mut rt = runtime();
        assert_eq!(
            rt.add_scope(
                Scope {
                    id: 3,
                    parent: Some(99),
                    lifetime: interval(0, 1)
                },
                &limits()
            ),
            Err(Error::Invalid("unknown parent scope"))
        );
        assert_eq!(
            rt.define(
                PropertyDefinition {
                    id: 1,
                    scope: 1,
                    key: 7,
                    validity: interval(0, 20),
                    precedence: 0,
                    value: DefinitionValue::Curve(vec![(0, 0), (0, 2)])
                },
                &limits()
            ),
            Err(Error::Invalid("property curve knots"))
        );
        define(
            &mut rt,
            2,
            1,
            DefinitionValue::Constant(i64::MAX),
            0,
            100,
            0,
        );
        define(&mut rt, 3, 2, DefinitionValue::Differential(1), 10, 80, 0);
        assert_eq!(
            rt.resolve(2, 7, 12, &limits()),
            Err(Error::Limit("property differential overflow"))
        );
    }

    #[test]
    fn enforces_counts_and_per_resolve_work_budget() {
        let mut rt = PropertyRuntime::new();
        let tiny = PropertyLimits {
            max_scopes: 1,
            ..limits()
        };
        rt.add_scope(
            Scope {
                id: 1,
                parent: None,
                lifetime: interval(0, 10),
            },
            &tiny,
        )
        .unwrap();
        assert_eq!(
            rt.add_scope(
                Scope {
                    id: 2,
                    parent: Some(1),
                    lifetime: interval(1, 2)
                },
                &tiny
            ),
            Err(Error::Limit("property scopes"))
        );
        let mut rt = runtime();
        define(&mut rt, 1, 1, DefinitionValue::Constant(2), 0, 100, 0);
        let tiny_work = PropertyLimits {
            max_work: 1,
            ..limits()
        };
        assert_eq!(
            rt.resolve(2, 7, 12, &tiny_work),
            Err(Error::Limit("property work"))
        );
    }

    #[test]
    fn depth_and_actual_curve_capacity_are_bounded() {
        let mut no_depth = PropertyRuntime::new();
        assert_eq!(
            no_depth.add_scope(
                Scope {
                    id: 1,
                    parent: None,
                    lifetime: interval(0, 10)
                },
                &PropertyLimits {
                    max_scope_depth: 0,
                    ..limits()
                },
            ),
            Err(Error::Limit("property scope depth"))
        );

        let mut rt = PropertyRuntime::new();
        let tight = PropertyLimits {
            max_bytes: 256,
            ..limits()
        };
        rt.add_scope(
            Scope {
                id: 1,
                parent: None,
                lifetime: interval(0, 10),
            },
            &tight,
        )
        .unwrap();
        let mut knots = Vec::with_capacity(100);
        knots.push((0, 1));
        assert_eq!(
            rt.define(
                PropertyDefinition {
                    id: 1,
                    scope: 1,
                    key: 7,
                    validity: interval(0, 10),
                    precedence: 0,
                    value: DefinitionValue::Curve(knots)
                },
                &tight,
            ),
            Err(Error::Limit("property bytes"))
        );
        // The rejected curve must not reserve a definition slot or consume
        // budget, so a small definition still fits under the same cap.
        rt.define(
            PropertyDefinition {
                id: 2,
                scope: 1,
                key: 7,
                validity: interval(0, 10),
                precedence: 0,
                value: DefinitionValue::Constant(3),
            },
            &tight,
        )
        .unwrap();
        assert_eq!(rt.resolve(1, 7, 1, &tight), Ok(PropertyState::Value(3)));
    }

    #[test]
    fn failed_scope_reserve_is_transactional() {
        let mut rt = PropertyRuntime::new();
        let tiny = PropertyLimits {
            max_bytes: 0,
            ..limits()
        };
        assert_eq!(
            rt.add_scope(
                Scope {
                    id: 1,
                    parent: None,
                    lifetime: interval(0, 10)
                },
                &tiny
            ),
            Err(Error::Limit("property bytes"))
        );
        assert_eq!(
            rt.add_scope(
                Scope {
                    id: 1,
                    parent: None,
                    lifetime: interval(0, 10)
                },
                &limits()
            ),
            Ok(())
        );
    }
}
