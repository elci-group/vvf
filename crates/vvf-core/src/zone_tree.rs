// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Zone trees (VVF-TD-002 Phase 03, Dynamic Zonalism): a background colour
//! plus validated [`ZoneDescriptor`]s, each with its own payload, composited
//! in a deterministic dependency order. The wire form is version 15
//! (`vvf_container::zoned`, `specs/reference-v15.md`).
use crate::{
    validate_registry, CompositionRule, Error, Limits, Rgb, Scene, ZoneClass, ZoneDescriptor,
    ZoneLimits,
};

/// What a zone draws over its rectangle and lifetime.
#[derive(Clone, Debug, PartialEq)]
pub enum ZonePayload {
    /// One colour everywhere in the zone (class Z0).
    Fill(Rgb),
    /// A complete VVF file of version 1–7 or 13 whose field is the zone's
    /// rectangle over its lifetime; `scene` is its parse.
    Nested { bytes: Vec<u8>, scene: Box<Scene> },
}

/// One zone of a tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub descriptor: ZoneDescriptor,
    pub payload: ZonePayload,
}

/// A zone tree: what a version 15 file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneTree {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
    /// Shown wherever no live zone covers a sample.
    pub background: Rgb,
    pub zones: Vec<Zone>,
}

/// Validates a tree's structure: the registry rules of
/// [`validate_registry`], containment of every child in its parent's
/// rectangle and lifetime, payload/class consistency and nested payload
/// geometry.
pub fn validate_tree(tree: &ZoneTree, limits: &Limits) -> Result<(), Error> {
    if tree.width == 0
        || tree.height == 0
        || tree.timebase_num == 0
        || tree.timebase_den == 0
        || tree.frame_count == 0
    {
        return Err(Error::Invalid("zone tree header"));
    }
    if tree.width as usize > limits.max_width
        || tree.height as usize > limits.max_height
        || (tree.width as usize).saturating_mul(tree.height as usize) > limits.max_pixels
        || tree.frame_count as usize > limits.max_frames
    {
        return Err(Error::Limit("zone tree dimensions"));
    }
    let descriptors: Vec<ZoneDescriptor> = tree
        .zones
        .iter()
        .map(|zone| zone.descriptor.clone())
        .collect();
    validate_registry(
        &descriptors,
        tree.width,
        tree.height,
        tree.frame_count,
        &ZoneLimits::default(),
    )?;
    for zone in &tree.zones {
        let d = &zone.descriptor;
        if let Some(parent) = d.parent() {
            let parent = descriptors
                .iter()
                .find(|other| other.id() == parent)
                .ok_or(Error::Invalid("zone parent reference"))?;
            let (inner, outer) = (d.rect(), parent.rect());
            if inner.x() < outer.x()
                || inner.y() < outer.y()
                || u64::from(inner.x()) + u64::from(inner.width())
                    > u64::from(outer.x()) + u64::from(outer.width())
                || u64::from(inner.y()) + u64::from(inner.height())
                    > u64::from(outer.y()) + u64::from(outer.height())
            {
                return Err(Error::Invalid("zone outside its parent"));
            }
            if d.lifetime().start() < parent.lifetime().start()
                || d.lifetime().end() > parent.lifetime().end()
            {
                return Err(Error::Invalid("zone lifetime outside its parent"));
            }
        }
        match &zone.payload {
            ZonePayload::Fill(_) => {
                if d.class() != ZoneClass::Z0 {
                    return Err(Error::Invalid("fill zone class"));
                }
            }
            ZonePayload::Nested { scene, .. } => {
                if d.class() == ZoneClass::Z0 {
                    return Err(Error::Invalid("nested zone class"));
                }
                let field = &scene.field;
                if field.width != d.rect().width()
                    || field.height != d.rect().height()
                    || field.frame_count != d.lifetime().end() - d.lifetime().start()
                    || field.timebase_num != tree.timebase_num
                    || field.timebase_den != tree.timebase_den
                {
                    return Err(Error::Invalid("zone payload geometry"));
                }
            }
        }
    }
    Ok(())
}

/// Composition order: a zone follows its parent and its dependencies;
/// among zones that are ready together, lower priority first, then lower
/// identifier, so higher priorities draw on top. The tree must validate
/// (which rules out cycles).
pub fn composition_order(tree: &ZoneTree) -> Result<Vec<usize>, Error> {
    let n = tree.zones.len();
    let index: std::collections::BTreeMap<u16, usize> = tree
        .zones
        .iter()
        .enumerate()
        .map(|(i, zone)| (zone.descriptor.id().0, i))
        .collect();
    let mut waiting = vec![0usize; n];
    let mut followers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, zone) in tree.zones.iter().enumerate() {
        for reference in zone
            .descriptor
            .parent()
            .iter()
            .chain(zone.descriptor.dependencies())
        {
            let source = *index
                .get(&reference.0)
                .ok_or(Error::Invalid("zone dependency reference"))?;
            followers[source].push(i);
            waiting[i] += 1;
        }
    }
    let key = |i: usize| {
        let d = &tree.zones[i].descriptor;
        (d.priority(), d.id().0, i)
    };
    let mut ready: std::collections::BTreeSet<(i32, u16, usize)> =
        (0..n).filter(|&i| waiting[i] == 0).map(key).collect();
    let mut order = Vec::with_capacity(n);
    while let Some(first) = ready.iter().next().copied() {
        ready.remove(&first);
        let i = first.2;
        order.push(i);
        for &next in &followers[i] {
            waiting[next] -= 1;
            if waiting[next] == 0 {
                ready.insert(key(next));
            }
        }
    }
    if order.len() != n {
        return Err(Error::Invalid("zone dependency cycle"));
    }
    Ok(order)
}

/// Composites `source` over `target` under `rule`, channel by channel.
pub fn composite(rule: CompositionRule, target: &mut Rgb, source: Rgb) {
    for ch in 0..3 {
        target[ch] = match rule {
            CompositionRule::Overwrite => source[ch],
            CompositionRule::Additive => target[ch].saturating_add(source[ch]),
            CompositionRule::Max => target[ch].max(source[ch]),
        };
    }
}
