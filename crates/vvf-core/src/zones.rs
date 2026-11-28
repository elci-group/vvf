// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Validated zonal descriptors (VVF-TD-002 §4.3-§4.5): rectangles, lifetimes,
//! complexity classes and a deterministic registry preflight. These are the
//! normative logical model, not the v7 wire ABI — wire version 7 (rectangular
//! schedule sharing) currently expands to plain pixel schedules without zone
//! descriptors; adoption lands in a later profile once composition and
//! resource-ownership contracts exist.
use crate::{add, bounded, Error};

/// Assignment marker for content outside every zone, mirroring
/// [`crate::NO_MODULATION`].
pub const NO_ZONE: u16 = u16::MAX;

/// Persistent zone identity across frames; [`NO_ZONE`] is reserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneId(pub u16);

/// Conceptual reconstruction complexity classes (§4.3), cheapest first:
/// Z0 persistent fill, Z1 static, Z2 simple procedural, Z3 compound
/// procedural, Z4 dense reconstruction, Z5 specialist reconstruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneClass {
    Z0,
    Z1,
    Z2,
    Z3,
    Z4,
    Z5,
}

impl ZoneClass {
    /// Ordinal rank from zero (persistent fill) to five (specialist).
    pub fn rank(self) -> u8 {
        self as u8
    }
}

/// Axis-aligned rectangle over half-open spans `[x, x + width)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Rect {
    /// Reject empty spans and coordinate sums beyond `u32`.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Result<Self, Error> {
        if width == 0 || height == 0 {
            return Err(Error::Invalid("zone rectangle dimensions"));
        }
        x.checked_add(width)
            .ok_or(Error::Limit("zone rectangle overflow"))?;
        y.checked_add(height)
            .ok_or(Error::Limit("zone rectangle overflow"))?;
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    pub fn x(&self) -> u32 {
        self.x
    }
    pub fn y(&self) -> u32 {
        self.y
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Half-open containment with overflow-free widening arithmetic.
    pub fn contains(&self, px: u32, py: u32) -> bool {
        let right = u64::from(self.x) + u64::from(self.width);
        let bottom = u64::from(self.y) + u64::from(self.height);
        (u64::from(self.x)..right).contains(&u64::from(px))
            && (u64::from(self.y)..bottom).contains(&u64::from(py))
    }

    /// Exclusive-overlap test in both axes; sums widen, never wrap.
    pub fn intersects(&self, other: &Rect) -> bool {
        let ax = u64::from(self.x);
        let ay = u64::from(self.y);
        let ar = ax + u64::from(self.width);
        let ab = ay + u64::from(self.height);
        let bx = u64::from(other.x);
        let by = u64::from(other.y);
        let br = bx + u64::from(other.width);
        let bb = by + u64::from(other.height);
        ax < br && bx < ar && ay < bb && by < ab
    }
}

/// Half-open tick interval `[start, end)` with strictly ordered bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemporalRange {
    start: u32,
    end: u32,
}

impl TemporalRange {
    pub fn new(start: u32, end: u32) -> Result<Self, Error> {
        if start >= end {
            return Err(Error::Invalid("zone temporal range"));
        }
        Ok(Self { start, end })
    }

    pub fn start(&self) -> u32 {
        self.start
    }
    pub fn end(&self) -> u32 {
        self.end
    }

    /// Half-open membership: `start <= tick < end`.
    pub fn contains_tick(&self, tick: u32) -> bool {
        (self.start..self.end).contains(&tick)
    }
}

/// Deterministic compositing primitive applied where zones overlap:
/// replacement, saturating addition or channel-wise maximum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositionRule {
    Overwrite,
    Additive,
    Max,
}

/// Zonal registry bounds, deliberately separate from [`crate::Limits`].
#[derive(Clone, Copy, Debug)]
pub struct ZoneLimits {
    pub max_zones: usize,
    pub max_zone_depth: usize,
    pub max_dependencies: usize,
}

impl Default for ZoneLimits {
    fn default() -> Self {
        Self {
            max_zones: 4096,
            max_zone_depth: 8,
            max_dependencies: 16,
        }
    }
}

/// One zone's geometry, lifetime, class and relational metadata
/// (VVF-TD-002 §4.5 core; payloads belong to later workstreams).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneDescriptor {
    id: ZoneId,
    rect: Rect,
    lifetime: TemporalRange,
    class: ZoneClass,
    priority: i32,
    parent: Option<ZoneId>,
    dependencies: Vec<ZoneId>,
    composition: CompositionRule,
}

impl ZoneDescriptor {
    /// Reject the reserved sentinel and self-references; spatial and temporal
    /// shape arrives pre-validated through [`Rect`] and [`TemporalRange`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: ZoneId,
        rect: Rect,
        lifetime: TemporalRange,
        class: ZoneClass,
        priority: i32,
        parent: Option<ZoneId>,
        dependencies: Vec<ZoneId>,
        composition: CompositionRule,
    ) -> Result<Self, Error> {
        if id.0 == NO_ZONE {
            return Err(Error::Invalid("reserved zone identifier"));
        }
        if parent == Some(id) || dependencies.contains(&id) {
            return Err(Error::Invalid("zone self reference"));
        }
        Ok(Self {
            id,
            rect,
            lifetime,
            class,
            priority,
            parent,
            dependencies,
            composition,
        })
    }

    /// Descriptor-local bounds; cross-zone topology belongs to
    /// [`validate_registry`].
    pub fn validate(&self, limits: &ZoneLimits) -> Result<(), Error> {
        if self.id.0 == NO_ZONE {
            return Err(Error::Invalid("reserved zone identifier"));
        }
        bounded(
            self.dependencies.len(),
            limits.max_dependencies,
            "zone dependencies",
        )
    }

    pub fn id(&self) -> ZoneId {
        self.id
    }
    pub fn rect(&self) -> Rect {
        self.rect
    }
    pub fn lifetime(&self) -> TemporalRange {
        self.lifetime
    }
    pub fn class(&self) -> ZoneClass {
        self.class
    }
    pub fn priority(&self) -> i32 {
        self.priority
    }
    pub fn parent(&self) -> Option<ZoneId> {
        self.parent
    }
    pub fn dependencies(&self) -> &[ZoneId] {
        &self.dependencies
    }
    pub fn composition(&self) -> CompositionRule {
        self.composition
    }
}

fn find(zones: &[ZoneDescriptor], id: ZoneId) -> Option<&ZoneDescriptor> {
    zones.iter().find(|zone| zone.id == id)
}

/// Preflight a complete registry against programme shape and limits: count,
/// uniqueness, containment, lifetimes, parent topology, iterative bounded
/// depth and dependency references. Parent identifiers strictly decrease, so
/// cycles are impossible by construction.
pub fn validate_registry(
    zones: &[ZoneDescriptor],
    width: u32,
    height: u32,
    frame_count: u32,
    limits: &ZoneLimits,
) -> Result<(), Error> {
    bounded(zones.len(), limits.max_zones, "zones")?;
    for zone in zones {
        zone.validate(limits)?;
    }
    for (index, zone) in zones.iter().enumerate() {
        if zones[..index].iter().any(|other| other.id == zone.id()) {
            return Err(Error::Invalid("duplicate zone identifier"));
        }
        let rect = zone.rect();
        if rect.x() + rect.width() > width || rect.y() + rect.height() > height {
            return Err(Error::Invalid("zone rectangle outside programme"));
        }
        if zone.lifetime().end() > frame_count {
            return Err(Error::Invalid("zone lifetime outside programme"));
        }
    }
    for zone in zones {
        if let Some(parent) = zone.parent() {
            if parent.0 >= zone.id().0 {
                return Err(Error::Invalid("zone parent topology"));
            }
            if find(zones, parent).is_none() {
                return Err(Error::Invalid("zone parent reference"));
            }
        }
        let mut depth = 1;
        let mut ancestor = zone.parent();
        while let Some(id) = ancestor {
            depth = add(depth, 1)?;
            bounded(depth, limits.max_zone_depth, "zone depth")?;
            ancestor = find(zones, id)
                .ok_or(Error::Invalid("zone parent reference"))?
                .parent();
        }
        bounded(depth, limits.max_zone_depth, "zone depth")?;
        for &dependency in zone.dependencies() {
            if dependency == zone.id() {
                return Err(Error::Invalid("zone self dependency"));
            }
            if find(zones, dependency).is_none() {
                return Err(Error::Invalid("zone dependency reference"));
            }
        }
    }
    // Kahn preflight includes both relation kinds. Each edge is visited
    // once after indexing; no recursive traversal or path expansion.
    let indices: std::collections::BTreeMap<_, _> = zones
        .iter()
        .enumerate()
        .map(|(i, zone)| (zone.id().0, i))
        .collect();
    let mut outgoing = Vec::new();
    outgoing
        .try_reserve_exact(zones.len())
        .map_err(|_| Error::Limit("zone topology allocation"))?;
    outgoing.resize_with(zones.len(), Vec::new);
    let mut degree = Vec::new();
    degree
        .try_reserve_exact(zones.len())
        .map_err(|_| Error::Limit("zone topology allocation"))?;
    degree.resize(zones.len(), 0usize);
    for (index, zone) in zones.iter().enumerate() {
        for reference in zone.parent().iter().chain(zone.dependencies()) {
            let source = *indices
                .get(&reference.0)
                .ok_or(Error::Invalid("zone dependency reference"))?;
            outgoing[source]
                .try_reserve(1)
                .map_err(|_| Error::Limit("zone topology allocation"))?;
            outgoing[source].push(index);
            degree[index] = add(degree[index], 1)?;
        }
    }
    let mut ready = Vec::new();
    ready
        .try_reserve_exact(zones.len())
        .map_err(|_| Error::Limit("zone topology allocation"))?;
    for (index, &count) in degree.iter().enumerate() {
        if count == 0 {
            ready.push(index);
        }
    }
    let mut cursor = 0;
    while cursor < ready.len() {
        for &target in &outgoing[ready[cursor]] {
            degree[target] -= 1;
            if degree[target] == 0 {
                ready.push(target);
            }
        }
        cursor += 1;
    }
    if cursor != zones.len() {
        return Err(Error::Invalid("zone dependency cycle"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect::new(x, y, w, h).unwrap()
    }

    fn life(start: u32, end: u32) -> TemporalRange {
        TemporalRange::new(start, end).unwrap()
    }

    fn build(
        id: u16,
        lifetime: TemporalRange,
        parent: Option<ZoneId>,
        deps: Vec<ZoneId>,
    ) -> Result<ZoneDescriptor, Error> {
        ZoneDescriptor::new(
            ZoneId(id),
            rect(0, 0, 2, 2),
            lifetime,
            ZoneClass::Z0,
            0,
            parent,
            deps,
            CompositionRule::Overwrite,
        )
    }

    fn zone(id: u16, rect: Rect, parent: Option<u16>, deps: &[u16]) -> ZoneDescriptor {
        ZoneDescriptor::new(
            ZoneId(id),
            rect,
            life(0, 8),
            ZoneClass::Z1,
            0,
            parent.map(ZoneId),
            deps.iter().copied().map(ZoneId).collect(),
            CompositionRule::Overwrite,
        )
        .unwrap()
    }

    fn registry(zones: &[ZoneDescriptor]) -> Result<(), Error> {
        validate_registry(zones, 8, 8, 8, &ZoneLimits::default())
    }

    #[test]
    fn rejects_dependency_cycles_including_parent_edges() {
        assert_eq!(
            registry(&[
                zone(1, rect(0, 0, 2, 2), None, &[2]),
                zone(2, rect(0, 0, 2, 2), None, &[1]),
            ]),
            Err(Error::Invalid("zone dependency cycle"))
        );
        assert_eq!(
            registry(&[
                zone(1, rect(0, 0, 2, 2), None, &[2]),
                zone(2, rect(0, 0, 2, 2), Some(1), &[]),
            ]),
            Err(Error::Invalid("zone dependency cycle"))
        );
        assert!(registry(&[
            zone(1, rect(0, 0, 2, 2), None, &[2]),
            zone(2, rect(0, 0, 2, 2), None, &[]),
        ])
        .is_ok());
    }

    #[test]
    fn valid_registry_round_trips_accessors_and_geometry() {
        let root = zone(1, rect(0, 0, 8, 8), None, &[]);
        let child = zone(2, rect(2, 2, 4, 4), Some(1), &[1]);
        let zones = [root.clone(), child.clone()];
        assert_eq!(registry(&zones), Ok(()));
        assert_eq!(
            (
                root.id(),
                root.rect(),
                root.lifetime(),
                root.class(),
                root.priority()
            ),
            (ZoneId(1), rect(0, 0, 8, 8), life(0, 8), ZoneClass::Z1, 0)
        );
        assert_eq!(
            (root.parent(), root.composition(), child.parent()),
            (None, CompositionRule::Overwrite, Some(ZoneId(1)))
        );
        assert_eq!(child.dependencies(), &[ZoneId(1)]);
        assert!(root.dependencies().is_empty());
        assert_eq!((ZoneClass::Z0.rank(), ZoneClass::Z5.rank()), (0, 5));
        assert!(child.rect().contains(2, 2) && child.rect().contains(5, 5));
        assert!(!child.rect().contains(6, 3) && !child.rect().contains(2, 6));
        assert!(root.rect().intersects(&child.rect()));
        assert!(!child.rect().intersects(&rect(6, 0, 2, 2)));
    }

    #[test]
    fn rejects_zero_overflowing_and_oversized_rectangles() {
        assert!(Rect::new(0, 0, 0, 4).is_err());
        assert!(Rect::new(0, 0, 4, 0).is_err());
        assert_eq!(
            Rect::new(u32::MAX, 0, 1, 1),
            Err(Error::Limit("zone rectangle overflow"))
        );
        let oversized = [zone(1, rect(0, 0, 9, 8), None, &[])];
        assert_eq!(
            registry(&oversized),
            Err(Error::Invalid("zone rectangle outside programme"))
        );
        let offset = [zone(1, rect(0, 0, 8, 9), None, &[])];
        assert!(registry(&offset).is_err());
    }

    #[test]
    fn rejects_duplicate_ids_reserved_ids_and_self_dependencies() {
        let twins = [
            zone(1, rect(0, 0, 2, 2), None, &[]),
            zone(1, rect(4, 0, 2, 2), None, &[]),
        ];
        assert_eq!(
            registry(&twins),
            Err(Error::Invalid("duplicate zone identifier"))
        );
        let sentinel = build(NO_ZONE, life(0, 1), None, Vec::new());
        assert_eq!(sentinel, Err(Error::Invalid("reserved zone identifier")));
        let self_dependency = build(1, life(0, 1), None, vec![ZoneId(1)]);
        assert_eq!(self_dependency, Err(Error::Invalid("zone self reference")));
    }

    #[test]
    fn rejects_unknown_parent_dependency_and_self_references() {
        let orphan = [zone(5, rect(0, 0, 2, 2), Some(3), &[])];
        assert_eq!(
            registry(&orphan),
            Err(Error::Invalid("zone parent reference"))
        );
        let forward = [
            zone(3, rect(0, 0, 2, 2), Some(4), &[]),
            zone(4, rect(0, 0, 2, 2), None, &[]),
        ];
        assert_eq!(
            registry(&forward),
            Err(Error::Invalid("zone parent topology"))
        );
        let dangling = [zone(1, rect(0, 0, 2, 2), None, &[7])];
        assert_eq!(
            registry(&dangling),
            Err(Error::Invalid("zone dependency reference"))
        );
    }

    #[test]
    fn rejects_parent_chains_deeper_than_the_limit() {
        let chain: Vec<_> = (0u16..6)
            .map(|index| zone(index, rect(0, 0, 2, 2), index.checked_sub(1), &[]))
            .collect();
        let strict = ZoneLimits {
            max_zone_depth: 4,
            ..ZoneLimits::default()
        };
        assert_eq!(
            validate_registry(&chain, 8, 8, 8, &strict),
            Err(Error::Limit("zone depth"))
        );
        assert_eq!(
            validate_registry(&chain, 8, 8, 8, &ZoneLimits::default()),
            Ok(())
        );
    }

    #[test]
    fn temporal_ranges_reject_empty_spans_and_out_of_programme_lifetimes() {
        assert!(TemporalRange::new(5, 5).is_err());
        assert!(TemporalRange::new(6, 5).is_err());
        let range = life(2, 5);
        assert_eq!((range.start(), range.end()), (2, 5));
        assert!(range.contains_tick(2) && range.contains_tick(4));
        assert!(!range.contains_tick(1) && !range.contains_tick(5));
        let expired = build(1, life(0, 9), None, Vec::new()).unwrap();
        assert_eq!(
            registry(&[expired]),
            Err(Error::Invalid("zone lifetime outside programme"))
        );
    }

    #[test]
    fn zone_and_dependency_count_bounds_are_enforced() {
        let roots = [
            zone(0, rect(0, 0, 2, 2), None, &[]),
            zone(1, rect(4, 0, 2, 2), None, &[]),
        ];
        let dependent = zone(2, rect(0, 4, 2, 2), None, &[0, 1]);
        let all = [roots[0].clone(), roots[1].clone(), dependent];
        assert_eq!(registry(&all), Ok(()));
        let tight = ZoneLimits {
            max_dependencies: 1,
            ..ZoneLimits::default()
        };
        assert_eq!(
            validate_registry(&all, 8, 8, 8, &tight),
            Err(Error::Limit("zone dependencies"))
        );
    }
}
