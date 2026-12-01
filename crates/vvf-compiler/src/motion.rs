// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact integer-translation sprite extraction for v2 motion caches.
//!
//! One binary-mask template is taken from the first tick at which any pixel
//! with an observed strict-majority background differs from that background.
//! The template is then located at each later tick by exact comparison: first
//! at the constant-velocity prediction and the previous position, then by a
//! bounded raster scan of anchor-coloured pixels, so there is no translation
//! search window. The sprite's interval ends at the first tick where it is not
//! found; a later reappearance (interior absence) or an ambiguous scan drops
//! that track only — its frames stay unexplained and discovery continues.
//!
//! Up to [`MAX_TRACKS`] sprites are discovered by repeating that search on the
//! residual: pixels a retained sprite explains (its opaque mask at its located
//! position) and components whose track was already dropped no longer seed a
//! search, in (first tick, raster anchor) order. While another retained
//! sprite paints a pixel, that pixel is excluded from a template comparison,
//! so a sprite stays trackable while a higher-stacked one slides across it.
//! Where two retained sprites paint one pixel at one tick, the source decides
//! the stacking: equal to exactly one template colour, that sprite paints
//! above the other; equal to neither, the later-discovered sprite of the pair
//! is dropped and the order re-derived (at most K−1 recomputes; a constraint
//! cycle drops its latest member); equal to both, no constraint. The
//! constraints are ordered by Kahn's algorithm with discovery order as the
//! tie-break, and caches are emitted bottom-most first as `cache_id` = rank
//! with priority 0, so the single-object case keeps `cache_id` 0 exactly as
//! before.
//!
//! Changes the sprites do not explain (later objects beyond the cap, pixels
//! without an observed majority) stay in ordinary per-pixel schedules. Pixels
//! no retained sprite ever covers keep their independent schedules; covered
//! pixels are re-planned exactly with ticks under any sprite treated as
//! unobserved. Occluded samples are never displayed: every sprite pixel that
//! is topmost at its tick equals the source there — directly, or because the
//! occluding sprite paints it — and the caller still decodes the complete
//! candidate and admits it only on a strict complete-file byte win.
//!
//! Boundaries: fixed templates (no changing appearance or mask), pure integer
//! translations, stacking only where two sprites actually cross, and at most
//! [`MAX_TRACKS`] objects — bounded multi-sprite extraction, not general
//! tracking; each discovery attempt pays the same per-object work envelope,
//! so exhaustion degrades to the independent field exactly as before, and a
//! track covering a single tick is dropped (it can never pay for its cache).

use crate::{container_work_bound, plan_pixel, reserve, CompileOptions, Work};
use vvf_core::{Error, Gate, GateKind, Limits, MotionCache, Programme, Rgb, Scene, Video};

/// Exact template verifications per tick for the anchor scan. Exceeding it
/// (many identically coloured candidates) conservatively rejects the sprite.
const SCAN_CANDIDATES: usize = 64;

/// Retained sprites per scene. Discovery stops at this cap; later objects
/// keep their per-pixel schedules. Well below the parser's 32-cache limit.
const MAX_TRACKS: usize = 4;

struct Template {
    width: u32,
    height: u32,
    appearance: Vec<Rgb>,
    mask: Vec<bool>,
    /// Raster-first opaque pixel, local to the template.
    anchor: (u32, u32),
}

/// A located sprite: its template, first tick and one position per tick.
struct Track {
    template: Template,
    first: usize,
    positions: Vec<(u32, u32)>,
}

enum Located {
    Found((u32, u32)),
    Absent,
    Ambiguous,
}

struct Frame<'a> {
    samples: &'a [Rgb],
    background: &'a [Rgb],
    known: &'a [bool],
    /// Pixels a retained sprite paints at this tick: not evidence here.
    covered: &'a [bool],
    width: u32,
    height: u32,
}

impl Frame<'_> {
    /// True when the template's opaque pixels at `(left, top)` all equal the
    /// source wherever no retained sprite already paints: pixels covered by a
    /// retained sprite are not evidence, and at least one visible pixel must
    /// match so a fully covered placement never verifies vacuously. The whole
    /// template rectangle must lie inside the frame.
    fn matches(
        &self,
        template: &Template,
        (left, top): (u32, u32),
        work: &mut Work,
    ) -> Result<bool, Error> {
        let inside = |start: u32, size: u32, limit: u32| matches!(start.checked_add(size), Some(end) if end <= limit);
        if !inside(left, template.width, self.width) || !inside(top, template.height, self.height) {
            return Ok(false);
        }
        // The sprite is present only where its anchor is not explained by an
        // observed background, matching the scan's candidate rule.
        let (anchor_x, anchor_y) = template.anchor;
        let anchor = (top + anchor_y) as usize * self.width as usize + (left + anchor_x) as usize;
        if self.known[anchor] && self.samples[anchor] == self.background[anchor] {
            return Ok(false);
        }
        work.charge(template.appearance.len())?;
        let mut verified = 0usize;
        for y in 0..template.height {
            for x in 0..template.width {
                let local = y as usize * template.width as usize + x as usize;
                if !template.mask[local] {
                    continue;
                }
                let index = (top + y) as usize * self.width as usize + (left + x) as usize;
                if self.covered[index] {
                    continue;
                }
                if self.samples[index] != template.appearance[local] {
                    return Ok(false);
                }
                verified += 1;
            }
        }
        Ok(verified != 0)
    }

    /// Try the hints, then scan for anchor-coloured pixels that are not
    /// explained by an observed background nor painted by a retained sprite.
    fn locate(
        &self,
        template: &Template,
        hints: &[(u32, u32)],
        work: &mut Work,
    ) -> Result<Located, Error> {
        for &hint in hints {
            if self.matches(template, hint, work)? {
                return Ok(Located::Found(hint));
            }
        }
        work.charge(self.samples.len())?;
        let (anchor_x, anchor_y) = template.anchor;
        let colour =
            template.appearance[anchor_y as usize * template.width as usize + anchor_x as usize];
        let mut verified = 0usize;
        for (index, sample) in self.samples.iter().enumerate() {
            if *sample != colour
                || (self.known[index] && *sample == self.background[index])
                || self.covered[index]
            {
                continue;
            }
            let x = (index % self.width as usize) as u32;
            let y = (index / self.width as usize) as u32;
            let (Some(left), Some(top)) = (x.checked_sub(anchor_x), y.checked_sub(anchor_y)) else {
                continue;
            };
            if hints.contains(&(left, top)) {
                continue;
            }
            if verified == SCAN_CANDIDATES {
                return Ok(Located::Ambiguous);
            }
            verified += 1;
            if self.matches(template, (left, top), work)? {
                return Ok(Located::Found((left, top)));
            }
        }
        Ok(Located::Absent)
    }
}

/// Build the single-sprite candidate scene, or `None` when no exact reused
/// sprite exists. `independent` is the already compiled per-pixel field.
pub(crate) fn candidate(
    video: &Video,
    independent: &Programme,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    if frames < 3 || video.width > i32::MAX as u32 || video.height > i32::MAX as u32 {
        return Ok(None);
    }
    // Conservative bound for the background, observation and coverage flags,
    // sort scratch, the trajectories of every retained sprite, union-find
    // labels, component and coverage maps, and the templates and dropped
    // components of up to MAX_TRACKS sprites, plus a one-gate-per-pixel field
    // before allocation. Larger re-planned schedules are bounded below.
    let per_pixel = std::mem::size_of::<Vec<Gate>>()
        + std::mem::size_of::<Gate>()
        + std::mem::size_of::<Rgb>()
        + 2 * std::mem::size_of::<bool>()
        + std::mem::size_of::<u32>()
        + (2 + 2 * MAX_TRACKS) * std::mem::size_of::<bool>()
        + MAX_TRACKS * std::mem::size_of::<Rgb>();
    let per_frame = std::mem::size_of::<u32>()
        + MAX_TRACKS * std::mem::size_of::<(i32, i32)>()
        + 2 * std::mem::size_of::<Rgb>()
        + std::mem::size_of::<bool>();
    let scratch_bytes = pixels
        .checked_mul(per_pixel)
        .and_then(|bytes| {
            frames
                .checked_mul(per_frame)
                .and_then(|extra| bytes.checked_add(extra))
        })
        .and_then(|bytes| bytes.checked_add(MAX_TRACKS * std::mem::size_of::<MotionCache>()))
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<Scene>()))
        .ok_or(Error::Limit("motion candidate allocation"))?;
    if scratch_bytes > limits.max_output_bytes {
        return Err(Error::Limit("motion candidate allocation"));
    }
    // Sorting packed RGB values permits deterministic exact mode counts without
    // a source-controlled hash table. Charge its bounded comparison envelope
    // plus all source scans before beginning the candidate search.
    let sort_levels = usize::BITS as usize - frames.leading_zeros() as usize;
    let search_work = pixels
        .checked_mul(frames)
        .and_then(|samples| samples.checked_mul(sort_levels + 8))
        .ok_or(Error::Limit("motion candidate work"))?;
    work.charge(search_work)?;
    let mut background = Vec::new();
    reserve(&mut background, pixels, limits)?;
    let mut known = Vec::new();
    reserve(&mut known, pixels, limits)?;
    let mut values = Vec::new();
    reserve(&mut values, frames, limits)?;
    for pixel in 0..pixels {
        values.clear();
        values.extend(video.frames.iter().map(|frame| pack(frame[pixel])));
        values.sort_unstable();
        let mut best = (0usize, 0u32);
        let mut cursor = 0;
        while cursor < values.len() {
            let value = values[cursor];
            let start = cursor;
            while cursor < values.len() && values[cursor] == value {
                cursor += 1;
            }
            let count = cursor - start;
            if count > best.0 {
                best = (count, value);
            }
        }
        // A persistent reference needs an observed strict majority; this
        // experiment never guesses unseen backgrounds. Other pixels are only
        // ever reproduced by their own schedules.
        let observed = best.0 > frames / 2;
        known.push(observed);
        background.push(if observed {
            unpack(best.1)
        } else {
            video.frames[0][pixel]
        });
    }
    // Residual discovery: repeat the bounded single-sprite search on the
    // pixels no retained sprite explains, at most MAX_TRACKS times. The first
    // search's envelope was charged above; every further attempt pays the
    // same per-object envelope before its scan, so work exhaustion degrades
    // to no motion exactly as for a single sprite.
    let max_tracks = MAX_TRACKS.min(limits.max_motion_caches);
    let mut tracks = Vec::new();
    reserve(&mut tracks, max_tracks, limits)?;
    let mut failed = Vec::new();
    reserve(&mut failed, max_tracks, limits)?;
    let source = Source {
        video,
        background: &background,
        known: &known,
    };
    for attempt in 0..max_tracks {
        if attempt > 0 {
            work.charge(search_work)?;
        }
        let Some(Seed {
            tick: seed_tick,
            bounds,
            component,
        }) = residual_seed(&source, &tracks, &failed, limits)?
        else {
            break;
        };
        let template = template_from_component(video, seed_tick, bounds, &component, limits)?;
        let seed = (bounds.0, bounds.1);
        match track_sprite(&source, template, seed_tick, seed, &tracks, limits, work)? {
            // A sprite covering fewer than two ticks can never pay for its
            // own cache record; dropping it leaves its frames unexplained
            // exactly like an ambiguous or reappearing track.
            Some(track) if track.positions.len() >= 2 => tracks.push(track),
            _ => failed.push((seed_tick, component)),
        }
    }
    if tracks.is_empty() {
        return Ok(None);
    }
    // Vertical order from the source wherever two sprites coincide.
    let stacked = stacking_order(video, tracks, work)?;
    let field = occluded_field(
        video,
        independent,
        options,
        &stacked,
        &background,
        limits,
        work,
    )?;
    let mut motion = Vec::new();
    reserve(&mut motion, stacked.len(), limits)?;
    for (rank, track) in stacked.into_iter().enumerate() {
        let Track {
            template,
            first,
            positions,
        } = track;
        let mut trajectory = Vec::new();
        reserve(&mut trajectory, positions.len(), limits)?;
        trajectory.extend(positions.iter().map(|&(x, y)| (x as i32, y as i32)));
        let end = first + positions.len();
        motion.push(MotionCache {
            cache_id: rank as u32,
            width: template.width,
            height: template.height,
            pixels: template.appearance,
            mask: template.mask,
            start_tick: first as u32,
            end_tick: end as u32,
            positions: trajectory,
            priority: 0,
        });
    }
    let scene = Scene {
        field,
        modulation: None,
        motion,
        gain: None,
        regional_gain: None,
    };

    scene.validate(limits)?;
    Ok(Some(scene))
}

/// Whether a retained sprite's opaque mask covers this pixel at this tick.
fn covers(track: &Track, tick: usize, pixel: usize, width: u32) -> bool {
    let Some(&(left, top)) = tick
        .checked_sub(track.first)
        .and_then(|index| track.positions.get(index))
    else {
        return false;
    };
    let x = (pixel % width as usize) as u32;
    let y = (pixel / width as usize) as u32;
    match (x.checked_sub(left), y.checked_sub(top)) {
        (Some(local_x), Some(local_y))
            if local_x < track.template.width && local_y < track.template.height =>
        {
            track.template.mask[local_y as usize * track.template.width as usize + local_x as usize]
        }
        _ => false,
    }
}

/// Whether any retained sprite's opaque mask covers this pixel at this tick.
fn explained_by(tracks: &[Track], tick: usize, pixel: usize, width: u32) -> bool {
    tracks.iter().any(|track| covers(track, tick, pixel, width))
}

fn position_at(track: &Track, tick: usize) -> Option<(u32, u32)> {
    tick.checked_sub(track.first)
        .and_then(|index| track.positions.get(index))
        .copied()
}

/// The video with its derived strict-majority background and observation
/// flags, shared by the residual discovery and the per-tick tracking.
struct Source<'a> {
    video: &'a Video,
    background: &'a [Rgb],
    known: &'a [bool],
}

/// A residual seed: its tick, the component's bounding box and membership.
struct Seed {
    tick: usize,
    bounds: (u32, u32, u32, u32),
    component: Vec<bool>,
}

/// First residual seed and its 4-connected component. The residual mask
/// excludes pixels without an observed background, pixels any retained sprite
/// explains, and pixels of components whose track was already dropped at this
/// tick. The component is derived with a union-find in raster order — each
/// pixel joins its left and upper neighbour, and roots are the smaller index —
/// so it never depends on traversal order.
fn residual_seed(
    source: &Source,
    tracks: &[Track],
    failed: &[(usize, Vec<bool>)],
    limits: &Limits,
) -> Result<Option<Seed>, Error> {
    let video = source.video;
    let background = source.background;
    let known = source.known;
    let pixels = video.frames[0].len();
    let width = video.width as usize;
    let height = video.height as usize;
    let residual = |tick: usize, pixel: usize| -> bool {
        if !known[pixel] || video.frames[tick][pixel] == background[pixel] {
            return false;
        }
        if explained_by(tracks, tick, pixel, video.width) {
            return false;
        }
        !failed
            .iter()
            .any(|(failed_tick, mask)| *failed_tick == tick && mask[pixel])
    };
    for tick in 0..video.frames.len() {
        let Some(seed) = (0..pixels).find(|&pixel| residual(tick, pixel)) else {
            continue;
        };
        let mut parent = Vec::new();
        reserve(&mut parent, pixels, limits)?;
        parent.resize(pixels, u32::MAX);
        let root = |mut node: usize, parent: &[u32]| -> usize {
            while parent[node] != node as u32 {
                node = parent[node] as usize;
            }
            node
        };
        for y in 0..height {
            for x in 0..width {
                let pixel = y * width + x;
                if !residual(tick, pixel) {
                    continue;
                }
                parent[pixel] = pixel as u32;
                for neighbour in [(x > 0).then(|| pixel - 1), (y > 0).then(|| pixel - width)]
                    .into_iter()
                    .flatten()
                {
                    if parent[neighbour] != u32::MAX {
                        let (a, b) = (root(pixel, &parent), root(neighbour, &parent));
                        parent[a.max(b)] = a.min(b) as u32;
                    }
                }
            }
        }
        let component_root = root(seed, &parent);
        let mut component = Vec::new();
        reserve(&mut component, pixels, limits)?;
        component.resize(pixels, false);
        let (mut left, mut top, mut right, mut bottom) = (video.width, u32::MAX, 0, 0);
        for pixel in 0..pixels {
            if parent[pixel] == u32::MAX || root(pixel, &parent) != component_root {
                continue;
            }
            let x = (pixel % width) as u32;
            let y = (pixel / width) as u32;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            component[pixel] = true;
        }
        if top == u32::MAX {
            continue;
        }
        return Ok(Some(Seed {
            tick,
            bounds: (left, top, right - left + 1, bottom - top + 1),
            component,
        }));
    }
    Ok(None)
}

/// Template of one component: the component's bounding box with membership as
/// opacity; the anchor is its raster-first opaque pixel.
fn template_from_component(
    video: &Video,
    tick: usize,
    (left, top, width, height): (u32, u32, u32, u32),
    component: &[bool],
    limits: &Limits,
) -> Result<Template, Error> {
    let visual_samples = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("motion appearance allocation"))?;
    let mut appearance = Vec::new();
    let mut mask = Vec::new();
    reserve(&mut appearance, visual_samples, limits)?;
    reserve(&mut mask, visual_samples, limits)?;
    let mut anchor = None;
    let frame = &video.frames[tick];
    for y in 0..height {
        for x in 0..width {
            let index = (top + y) as usize * video.width as usize + (left + x) as usize;
            let opaque = component[index];
            if opaque && anchor.is_none() {
                anchor = Some((x, y));
            }
            mask.push(opaque);
            appearance.push(if opaque { frame[index] } else { [0; 3] });
        }
    }
    let anchor = anchor.ok_or(Error::Invalid("motion template anchor"))?;
    Ok(Template {
        width,
        height,
        appearance,
        mask,
        anchor,
    })
}

/// Mark the pixels the retained sprites paint at this tick, so a template is
/// only verified where the source itself is visible.
fn stamp_covered(
    covered: &mut [bool],
    retained: &[Track],
    tick: usize,
    width: u32,
    work: &mut Work,
) -> Result<(), Error> {
    covered.fill(false);
    for track in retained {
        let Some((left, top)) = position_at(track, tick) else {
            continue;
        };
        work.charge(track.template.mask.len())?;
        for y in 0..track.template.height {
            for x in 0..track.template.width {
                if track.template.mask[y as usize * track.template.width as usize + x as usize] {
                    covered[(top + y) as usize * width as usize + (left + x) as usize] = true;
                }
            }
        }
    }
    Ok(())
}

/// Locate one template at every tick after its seed with the existing bounded
/// machinery: constant-velocity prediction and previous position first, then
/// a bounded raster scan of anchor-coloured pixels. The first absent tick ends
/// the sprite's interval; an ambiguous scan or a later reappearance drops the
/// whole track (`None`), leaving its frames unexplained for the residual loop
/// instead of aborting the candidate.
fn track_sprite(
    source: &Source,
    template: Template,
    seed_tick: usize,
    seed: (u32, u32),
    retained: &[Track],
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Track>, Error> {
    let video = source.video;
    let background = source.background;
    let known = source.known;
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    let mut positions = Vec::new();
    reserve(&mut positions, frames - seed_tick, limits)?;
    positions.push(seed);
    let mut covered = Vec::new();
    reserve(&mut covered, pixels, limits)?;
    covered.resize(pixels, false);
    let mut end = frames;
    for tick in seed_tick + 1..frames {
        stamp_covered(&mut covered, retained, tick, video.width, work)?;
        let view = Frame {
            samples: &video.frames[tick],
            background,
            known,
            covered: &covered,
            width: video.width,
            height: video.height,
        };
        let previous = positions[positions.len() - 1];
        let mut hints = [previous; 2];
        let mut hint_count = 1;
        if let Some(&before) = positions
            .len()
            .checked_sub(2)
            .and_then(|i| positions.get(i))
        {
            // Constant-velocity prediction first, then a stationary sprite.
            let predict =
                |now: u32, then: u32| (2 * i64::from(now) - i64::from(then)).try_into().ok();
            if let (Some(x), Some(y)) =
                (predict(previous.0, before.0), predict(previous.1, before.1))
            {
                hints = [(x, y), previous];
                hint_count = 2;
            }
        }
        match view.locate(&template, &hints[..hint_count], work)? {
            Located::Found(position) => positions.push(position),
            Located::Absent => {
                end = tick;
                break;
            }
            Located::Ambiguous => return Ok(None),
        }
    }
    // Interior absence: once missing, the same sprite must not reappear.
    for tick in end.saturating_add(1)..frames {
        stamp_covered(&mut covered, retained, tick, video.width, work)?;
        let view = Frame {
            samples: &video.frames[tick],
            background,
            known,
            covered: &covered,
            width: video.width,
            height: video.height,
        };
        if !matches!(view.locate(&template, &[], work)?, Located::Absent) {
            return Ok(None);
        }
    }
    Ok(Some(Track {
        template,
        first: seed_tick,
        positions,
    }))
}

/// Vertical sprite order derived from the source: at every pixel two
/// retained sprites paint at one tick, the sprite whose template colour
/// equals the source there paints above the other; a pixel matching neither
/// colour is a conflict and drops the later-discovered sprite of the pair.
/// The constraints must form a DAG; the final order is a Kahn topological
/// sort of the draw-before edges with discovery order as the tie-break,
/// returning the tracks bottom-most first.
fn stacking_order(
    video: &Video,
    mut tracks: Vec<Track>,
    work: &mut Work,
) -> Result<Vec<Track>, Error> {
    let frames = video.frames.len();
    loop {
        let count = tracks.len();
        // Bounded stacking envelope: every pair, every tick, overlap stamps
        // of the largest template — at most six pairs over four sprites.
        let area = tracks
            .iter()
            .map(|track| track.template.appearance.len())
            .max()
            .unwrap_or(0);
        let pairs = count * count.saturating_sub(1) / 2;
        work.charge(
            pairs
                .checked_mul(frames)
                .and_then(|ticks| ticks.checked_mul(area))
                .ok_or(Error::Limit("motion stacking work"))?,
        )?;
        // above[i][j]: sprite i paints above sprite j.
        let mut above = [[false; MAX_TRACKS]; MAX_TRACKS];
        let mut dropped = None;
        'pairs: for i in 0..count {
            for j in i + 1..count {
                for tick in 0..frames {
                    let (Some((ax, ay)), Some((bx, by))) =
                        (position_at(&tracks[i], tick), position_at(&tracks[j], tick))
                    else {
                        continue;
                    };
                    let left = ax.max(bx);
                    let top = ay.max(by);
                    let right = (ax + tracks[i].template.width).min(bx + tracks[j].template.width);
                    let bottom =
                        (ay + tracks[i].template.height).min(by + tracks[j].template.height);
                    for y in top..bottom {
                        for x in left..right {
                            let ai = (y - ay) as usize * tracks[i].template.width as usize
                                + (x - ax) as usize;
                            let bi = (y - by) as usize * tracks[j].template.width as usize
                                + (x - bx) as usize;
                            if !tracks[i].template.mask[ai] || !tracks[j].template.mask[bi] {
                                continue;
                            }
                            let source =
                                video.frames[tick][y as usize * video.width as usize + x as usize];
                            let own = tracks[i].template.appearance[ai];
                            let other = tracks[j].template.appearance[bi];
                            if source == own && source != other {
                                above[i][j] = true;
                            } else if source == other && source != own {
                                above[j][i] = true;
                            } else if source != own && source != other {
                                // Neither sprite reproduces the source here:
                                // drop the later-discovered one, re-derive.
                                dropped = Some(j);
                                break 'pairs;
                            }
                        }
                    }
                }
            }
        }
        if let Some(later) = dropped {
            tracks.remove(later);
            continue;
        }
        // Kahn topological sort over the draw-before edges — the sprite
        // painted above draws after — with the ascending scan breaking ties
        // by discovery order. Leftover nodes form a cycle: drop the
        // latest-discovered one and re-derive (bounded recomputes).
        let mut indegree = [0usize; MAX_TRACKS];
        for i in 0..count {
            indegree[i] = above[i][..count].iter().filter(|&&set| set).count();
        }
        let mut placed = [false; MAX_TRACKS];
        let mut order = Vec::new();
        for _ in 0..count {
            let Some(node) = (0..count).find(|&node| !placed[node] && indegree[node] == 0) else {
                break;
            };
            placed[node] = true;
            for other in 0..count {
                if above[other][node] {
                    indegree[other] -= 1;
                }
            }
            order.push(node);
        }
        if order.len() == count {
            let mut slots: Vec<Option<Track>> = tracks.drain(..).map(Some).collect();
            let stacked = order
                .into_iter()
                .map(|node| slots[node].take())
                .collect::<Vec<_>>();
            return Ok(stacked.into_iter().flatten().collect());
        }
        let Some(cycle) = (0..count).rev().find(|&node| !placed[node]) else {
            return Ok(Vec::new());
        };
        tracks.remove(cycle);
    }
}

/// Field under the retained sprites: never-covered pixels keep their
/// independent schedules (re-planned exactly when the profile is lossy),
/// pixels whose visible samples share one value become one constant gate, and
/// other covered pixels are re-planned with ticks under any sprite occluded —
/// interpolated between their visible neighbours. Every visible sprite pixel
/// equals the source at its tick, so the exactness of each sprite composes.
fn occluded_field(
    video: &Video,
    independent: &Programme,
    options: &CompileOptions,
    tracks: &[Track],
    background: &[Rgb],
    limits: &Limits,
    work: &mut Work,
) -> Result<Programme, Error> {
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    let exact = CompileOptions {
        max_error: 0,
        ..options.clone()
    };
    let mut covered = Vec::new();
    reserve(&mut covered, pixels, limits)?;
    covered.resize(pixels, false);
    for track in tracks {
        let Track {
            template,
            positions,
            ..
        } = track;
        for &(left, top) in positions {
            work.charge(template.mask.len())?;
            for y in 0..template.height {
                for x in 0..template.width {
                    if template.mask[y as usize * template.width as usize + x as usize] {
                        covered[(top + y) as usize * video.width as usize + (left + x) as usize] =
                            true;
                    }
                }
            }
        }
    }
    // Every pixel's visible samples are scanned once for the constant test.
    work.charge(
        pixels
            .checked_mul(frames)
            .ok_or(Error::Limit("motion field work"))?,
    )?;
    let mut programmes = Vec::new();
    reserve(&mut programmes, pixels, limits)?;
    let mut timeline = Vec::new();
    reserve(&mut timeline, frames, limits)?;
    let mut hidden = Vec::new();
    reserve(&mut hidden, frames, limits)?;
    let mut total_gates = 0usize;
    let mut total_knots = 0usize;
    let mut programme_bytes = pixels
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .ok_or(Error::Limit("motion field allocation"))?;
    for pixel in 0..pixels {
        hidden.clear();
        hidden.extend((0..frames).map(|tick| explained_by(tracks, tick, pixel, video.width)));
        let mut visible = (0..frames).filter(|&tick| !hidden[tick]);
        let reference = visible.next().map(|tick| video.frames[tick][pixel]);
        let constant = match reference {
            Some(value) => visible.all(|tick| video.frames[tick][pixel] == value),
            None => true,
        };
        let (gates, gate_bytes) = if constant {
            let reference = reference.unwrap_or(background[pixel]);
            let mut schedule = Vec::new();
            reserve(&mut schedule, 1, limits)?;
            schedule.push(Gate {
                start: 0,
                end: frames as u32,
                reference,
                kind: GateKind::Constant,
            });
            (schedule, std::mem::size_of::<Gate>())
        } else if !covered[pixel] && options.max_error == 0 {
            let source = &independent.pixels[pixel];
            work.charge(source.len())?;
            let mut schedule = Vec::new();
            reserve(&mut schedule, source.len(), limits)?;
            schedule.extend(source.iter().cloned());
            let bytes = schedule_bytes(&schedule)?;
            (schedule, bytes)
        } else {
            timeline.clear();
            timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
            fill_hidden(&mut timeline, &hidden);
            let output_budget = limits
                .max_output_bytes
                .checked_sub(programme_bytes)
                .ok_or(Error::Limit("motion field allocation"))?;
            plan_pixel(
                &timeline,
                &exact,
                limits,
                work,
                output_budget,
                limits.max_gates.saturating_sub(total_gates),
                limits.max_knots.saturating_sub(total_knots),
            )?
        };
        programme_bytes = programme_bytes
            .checked_add(gate_bytes)
            .ok_or(Error::Limit("motion field allocation"))?;
        if programme_bytes > limits.max_output_bytes {
            return Err(Error::Limit("motion field allocation"));
        }
        total_gates = total_gates
            .checked_add(gates.len())
            .ok_or(Error::Limit("motion field gate count"))?;
        if total_gates > limits.max_gates {
            return Err(Error::Limit("motion field gate count"));
        }
        for gate in &gates {
            if let GateKind::PiecewiseLinear { knots } = &gate.kind {
                total_knots = total_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("motion field knot count"))?;
                if total_knots > limits.max_knots {
                    return Err(Error::Limit("motion field knot count"));
                }
            }
        }
        programmes.push(gates);
    }
    Ok(Programme {
        width: video.width,
        height: video.height,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frame_count: frames as u32,
        pixels: programmes,
    })
}

fn schedule_bytes(schedule: &[Gate]) -> Result<usize, Error> {
    schedule.iter().try_fold(0usize, |bytes, gate| {
        let extra = match &gate.kind {
            GateKind::PiecewiseLinear { knots } => {
                knots.len().checked_mul(std::mem::size_of::<(u32, Rgb)>())
            }
            GateKind::Raw { samples } => samples.len().checked_mul(std::mem::size_of::<Rgb>()),
            _ => Some(0),
        };
        extra
            .and_then(|extra| extra.checked_add(std::mem::size_of::<Gate>()))
            .and_then(|gate_bytes| bytes.checked_add(gate_bytes))
            .ok_or(Error::Limit("motion field allocation"))
    })
}

/// Replace hidden samples by integer interpolation between the nearest
/// visible neighbours, holding the nearest one at either end. At least one
/// sample is visible; the values are never displayed.
fn fill_hidden(timeline: &mut [Rgb], hidden: &[bool]) {
    let mut previous: Option<usize> = None;
    let mut tick = 0;
    while tick < timeline.len() {
        if !hidden[tick] {
            previous = Some(tick);
            tick += 1;
            continue;
        }
        let run_end = (tick..timeline.len())
            .find(|&t| !hidden[t])
            .unwrap_or(timeline.len());
        for t in tick..run_end {
            timeline[t] = match (previous, (run_end < timeline.len()).then_some(run_end)) {
                (Some(a), Some(b)) => std::array::from_fn(|c| {
                    let (low, high) = (i64::from(timeline[a][c]), i64::from(timeline[b][c]));
                    let offset = (high - low) * (t - a) as i64 / (b - a) as i64;
                    (low + offset) as u8
                }),
                (Some(a), None) => timeline[a],
                (None, Some(b)) => timeline[b],
                (None, None) => timeline[t],
            };
        }
        tick = run_end;
    }
}

/// Bound the optional encode/parse/decode work for admission. The cached
/// field may carry several gates per pixel, so per-frame decoding charges the
/// lookup and knot evaluation of the largest schedule, plus the overlay.
pub(crate) fn verification_work(
    independent: &Scene,
    candidate: &Scene,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<usize, Error> {
    let baseline = container_work_bound(independent, limits, work)?;
    let cached = container_work_bound(candidate, limits, work)?;
    let pixels = video.frames[0].len();
    work.charge(candidate.field.pixels.len())?;
    let (longest, knots) = candidate
        .field
        .pixels
        .iter()
        .fold((1usize, 0usize), |(n, k), s| {
            let knots = s
                .iter()
                .map(|gate| match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => knots.len(),
                    _ => 0,
                })
                .max()
                .unwrap_or(0);
            (n.max(s.len()), k.max(knots))
        });
    let lookup = usize::BITS as usize - longest.leading_zeros() as usize;
    let overlay = candidate
        .motion
        .iter()
        .try_fold(0usize, |n, cache| n.checked_add(cache.pixels.len()))
        .ok_or(Error::Limit("motion verification work"))?;
    // The generous per-pixel envelope includes lookup, integer evaluation,
    // occupancy and comparison.
    let frame_work = pixels
        .checked_mul(16 + lookup + knots)
        .and_then(|cost| cost.checked_add(overlay))
        .and_then(|cost| cost.checked_add(64))
        .ok_or(Error::Limit("motion verification work"))?;
    baseline
        .checked_add(
            cached
                .checked_mul(4)
                .ok_or(Error::Limit("motion verification work"))?,
        )
        .and_then(|cost| {
            frame_work
                .checked_mul(video.frames.len())
                .and_then(|decode| cost.checked_add(decode))
        })
        .ok_or(Error::Limit("motion verification work"))
}

fn pack(rgb: Rgb) -> u32 {
    (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
}

fn unpack(value: u32) -> Rgb {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile, compile_scene, SceneCompileOptions};
    use vvf_container::{encode_scene, parse_scene, EncodeOptions};
    use vvf_decoder::Decoder;

    type TestResult = Result<(), Error>;

    /// Per-object search envelope for the tests that need a work budget.
    const OBJECTS: usize = 4;

    /// The deterministic 16x12, 32-tick conformance sources of `vvf-verify`
    /// (replicated here: `vvf-verify` depends on this crate).
    fn synthetic(name: &str) -> Video {
        let (width, height, count) = (16u32, 12u32, 32u32);
        let mut frames = Vec::new();
        for t in 0..count {
            let mut frame = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let base = [x as u8 * 9, y as u8 * 13, (x + y) as u8 * 5];
                    let rgb = match name {
                        "moving" => {
                            let left = t % 13;
                            if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                                [240, 200, 20]
                            } else {
                                base
                            }
                        }
                        "overlap" => {
                            let left = t % 13;
                            if (4..7).contains(&y) && (13 - left..16 - left).contains(&x) {
                                [20, 220, 240]
                            } else if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                                [240, 200, 20]
                            } else {
                                base
                            }
                        }
                        "two-objects" => {
                            let left_a = (2 * t) % 13;
                            if (2..5).contains(&y) && (left_a..left_a + 3).contains(&x) {
                                [240, 200, 20]
                            } else if t >= 8 {
                                let left_b = (13 - t % 13) % 13;
                                if (7..10).contains(&y) && (left_b..left_b + 3).contains(&x) {
                                    [20, 220, 240]
                                } else {
                                    base
                                }
                            } else {
                                base
                            }
                        }
                        _ => unreachable!("unknown synthetic source"),
                    };
                    frame.push(rgb);
                }
            }
            frames.push(frame);
        }
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        }
    }

    /// A gradient clip of `frames` ticks whose pixels `layer` may override;
    /// `None` keeps the conformance gradient base.
    fn clip(
        width: u32,
        height: u32,
        frames: u32,
        layer: impl Fn(u32, u32, u32) -> Option<Rgb>,
    ) -> Video {
        let mut frames_out = Vec::new();
        for t in 0..frames {
            let mut frame = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    // Wrapping keeps debug builds safe at sizes where the
                    // conformance base formula leaves the u8 range.
                    let base = [
                        (x as u8).wrapping_mul(9),
                        (y as u8).wrapping_mul(13),
                        (x as u8).wrapping_add(y as u8).wrapping_mul(5),
                    ];
                    frame.push(layer(t, x, y).unwrap_or(base));
                }
            }
            frames_out.push(frame);
        }
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frames: frames_out,
        }
    }

    fn encoding(options: &SceneCompileOptions) -> EncodeOptions {
        EncodeOptions {
            shared_functions: options.shared_functions,
            subspacing: options.subspacing,
            regions: options.regions,
            dcss: options.dcss,
            null_classing: options.null_classing,
        }
    }

    /// Run the motion candidate exactly as the scene compiler does.
    fn candidate_for(video: &Video) -> Result<Option<Scene>, Error> {
        let options = SceneCompileOptions::default();
        let limits = Limits::default();
        let independent = compile(video, &options.pixels, &limits)?;
        let mut work = Work::new(options.pixels.max_work.min(limits.max_work));
        candidate(video, &independent, &options.pixels, &limits, &mut work)
    }

    /// Encode the scene, re-parse it and decode every tick against the source.
    fn assert_file_exact(scene: &Scene, video: &Video) -> TestResult {
        let options = SceneCompileOptions::default();
        let limits = Limits::default();
        let bytes = encode_scene(scene, &encoding(&options), &limits)?;
        let decoder = Decoder::new_scene(parse_scene(&bytes, &limits)?, limits)?;
        for (tick, expected) in video.frames.iter().enumerate() {
            assert_eq!(decoder.decode_frame(tick as u32)?, *expected, "tick {tick}");
        }
        Ok(())
    }

    /// Test-only SHA-256 (FIPS 180-4) so the golden-byte regression can pin a
    /// compact digest; `vvf-verify` owns the shared implementation and depends
    /// on this crate.
    fn sha256(bytes: &[u8]) -> [u8; 32] {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut message = bytes.to_vec();
        let bits = (bytes.len() as u64) * 8;
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bits.to_be_bytes());
        let mut state = [
            0x6a09e667u32,
            0xbb67ae85,
            0x3c6ef372,
            0xa54ff53a,
            0x510e527f,
            0x9b05688c,
            0x1f83d9ab,
            0x5be0cd19,
        ];
        for block in message.chunks(64) {
            let mut w = [0u32; 64];
            for (index, word) in block.chunks(4).enumerate() {
                w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
            }
            for index in 16..64 {
                let s0 = w[index - 15].rotate_right(7)
                    ^ w[index - 15].rotate_right(18)
                    ^ (w[index - 15] >> 3);
                let s1 = w[index - 2].rotate_right(17)
                    ^ w[index - 2].rotate_right(19)
                    ^ (w[index - 2] >> 10);
                w[index] = w[index - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[index - 7])
                    .wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
            for index in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = h
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[index])
                    .wrapping_add(w[index]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);
                h = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
                *slot = slot.wrapping_add(value);
            }
        }
        let mut digest = [0u8; 32];
        for (index, word) in state.iter().enumerate() {
            digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    fn hex(digest: &[u8; 32]) -> String {
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    /// Byte regression: the single-object path must stay byte-identical. The
    /// digest below was captured from the pre-multi-object implementation on
    /// the `moving` conformance source (replicated above) through the same
    /// `compile_scene`/`encode_scene` path this module's tests use.
    #[test]
    fn single_object_matches_previous_bytes() {
        const GOLDEN: &str = "9dff7270776871bf5f42ce5e305fba5978350ce02b695b985ee8c4960d48f38f";
        let video = synthetic("moving");
        let options = SceneCompileOptions::default();
        let limits = Limits::default();
        let scene = compile_scene(&video, &options, &limits).unwrap();
        let bytes = encode_scene(&scene, &encoding(&options), &limits).unwrap();
        assert_eq!(hex(&sha256(&bytes)), GOLDEN, "captured encode bytes");
        // Emission conventions of the single sprite: rank 0, priority 0.
        assert_eq!(scene.motion.len(), 1);
        assert_eq!(scene.motion[0].cache_id, 0);
        assert_eq!(scene.motion[0].priority, 0);
    }

    #[test]
    fn two_components_at_first_tick_split_into_two_tracks() -> TestResult {
        // Two disjoint boxes moving in opposite directions from the first
        // tick; the residual loop must retain one sprite per component.
        let video = clip(16, 12, 13, |t, x, y| {
            if (3..6).contains(&y) && (t..t + 3).contains(&x) {
                Some([240, 200, 20])
            } else if (7..10).contains(&y) && (13 - t..16 - t).contains(&x) {
                Some([20, 220, 240])
            } else {
                None
            }
        });
        let scene = candidate_for(&video)?.ok_or(Error::Invalid("expected candidate"))?;
        assert_eq!(scene.motion.len(), 2);
        // No pixel is painted by both sprites, so no stacking constraint
        // exists and discovery order decides the ranks.
        assert_eq!(scene.motion[0].cache_id, 0);
        assert_eq!(scene.motion[0].pixels[0], [240, 200, 20]);
        assert_eq!(scene.motion[0].start_tick, 0);
        assert_eq!(scene.motion[0].end_tick, 13);
        assert_eq!(scene.motion[1].cache_id, 1);
        assert_eq!(scene.motion[1].pixels[0], [20, 220, 240]);
        assert_eq!(scene.motion[1].start_tick, 0);
        for cache in &scene.motion {
            assert_eq!(cache.priority, 0);
        }
        assert_file_exact(&scene, &video)
    }

    #[test]
    fn delayed_entry_found_in_residual_iteration() -> TestResult {
        // The second object appears at tick 4; the first residual iteration
        // still finds it after the moving box explains its own pixels.
        let video = clip(16, 12, 24, |t, x, y| {
            let left = t % 13;
            if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                Some([240, 200, 20])
            } else if (4..13).contains(&t) && (7..10).contains(&y) && (10..13).contains(&x) {
                Some([20, 220, 240])
            } else {
                None
            }
        });
        let scene = candidate_for(&video)?.ok_or(Error::Invalid("expected candidate"))?;
        assert_eq!(scene.motion.len(), 2);
        assert_eq!(scene.motion[0].start_tick, 0);
        assert_eq!(scene.motion[0].end_tick, 24);
        let delayed = scene
            .motion
            .iter()
            .find(|cache| cache.pixels[0] == [20, 220, 240])
            .ok_or(Error::Invalid("missing delayed sprite"))?;
        assert_eq!(delayed.cache_id, 1);
        assert_eq!(delayed.start_tick, 4);
        assert_eq!(delayed.end_tick, 13);
        assert_file_exact(&scene, &video)
    }

    #[test]
    fn max_tracks_cap_keeps_first_four_in_discovery_order() -> TestResult {
        // Five disjoint objects in separated rows, discovered top-to-bottom;
        // the cap retains the first four and the fifth stays in per-pixel
        // schedules.
        let colours: [[u8; 3]; 5] = [
            [240, 200, 20],
            [20, 220, 240],
            [200, 40, 200],
            [40, 200, 40],
            [200, 200, 40],
        ];
        let video = clip(16, 15, 13, |t, x, y| {
            for (k, colour) in colours.iter().enumerate() {
                let left = ((k as u32 + 1) * t) % 14;
                if ((3 * k as u32)..(3 * k as u32 + 2)).contains(&y)
                    && (left..left + 2).contains(&x)
                {
                    return Some(*colour);
                }
            }
            None
        });
        let scene = candidate_for(&video)?.ok_or(Error::Invalid("expected candidate"))?;
        assert_eq!(scene.motion.len(), OBJECTS);
        for (rank, cache) in scene.motion.iter().enumerate() {
            assert_eq!(cache.cache_id, rank as u32);
            assert_eq!(cache.priority, 0);
            assert_eq!(cache.pixels[0], colours[rank]);
        }
        // The fifth object's home row keeps its own changing schedules.
        let fifth_pixel = 13 * 16 + 8;
        assert!(scene.field.pixels[fifth_pixel].len() > 1);
        assert_file_exact(&scene, &video)
    }

    #[test]
    fn crossing_objects_derive_stacking_order() -> TestResult {
        // The conformance overlap source: two boxes slide across each other,
        // the source paints the cyan box last, and the derived order must put
        // cyan above yellow so the decoded file stays exact.
        let video = synthetic("overlap");
        let scene = candidate_for(&video)?.ok_or(Error::Invalid("expected candidate"))?;
        assert_eq!(scene.motion.len(), 2);
        assert_eq!(scene.motion[0].cache_id, 0);
        assert_eq!(scene.motion[0].pixels[0], [240, 200, 20]);
        assert_eq!(scene.motion[1].cache_id, 1);
        assert_eq!(scene.motion[1].pixels[0], [20, 220, 240]);
        assert_file_exact(&scene, &video)
    }

    #[test]
    fn overlap_conflict_drops_later_track_or_rejects() -> TestResult {
        // Overlap pixels of a third colour match neither template: the
        // derivation drops the later sprite of the pair and re-derives; here
        // both boxes reappear after their crossing, so every attempt drops
        // its track and the candidate is rejected without panicking.
        let video = clip(16, 12, 13, |t, x, y| {
            if (3..6).contains(&y) && (t..t + 3).contains(&x) {
                Some([240, 200, 20])
            } else if (4..7).contains(&y) && (13 - t..16 - t).contains(&x) {
                if (t..t + 3).contains(&x) {
                    Some([110, 110, 50])
                } else {
                    Some([200, 40, 200])
                }
            } else {
                None
            }
        });
        let scene = candidate_for(&video)?;
        if let Some(scene) = scene {
            // Whatever is retained must still decode exactly.
            assert_file_exact(&scene, &video)?;
        }
        Ok(())
    }

    #[test]
    fn ambiguity_and_interior_absence_drop_only_that_track() -> TestResult {
        // One moving box (retained), one object visible, gone, visible again
        // (interior absence drops it), one one-tick sprite whose anchor
        // colour floods the bounded scan (ambiguity drops it), and isolated
        // decoy pixels of that colour (the first becomes a legitimate short
        // sprite). Only the pathological tracks disappear.
        const DECOYS: usize = SCAN_CANDIDATES + 1;
        let video = clip(32, 20, 32, |t, x, y| {
            let left = t % 13;
            if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                return Some([240, 200, 20]);
            }
            if (8..11).contains(&x) && (8..10).contains(&y) && (t < 4 || (20..24).contains(&t)) {
                return Some([80, 80, 80]);
            }
            if t == 0 && (2..4).contains(&x) && y == 9 {
                return Some(if x == 2 { [9, 9, 9] } else { [7, 7, 7] });
            }
            for index in 0..DECOYS {
                let decoy = (2 * (index % 16) as u32, (11 + 2 * (index / 16)) as u32);
                if (x, y) == decoy && t < 8 {
                    return Some([9, 9, 9]);
                }
            }
            None
        });
        let scene = candidate_for(&video)?.ok_or(Error::Invalid("expected candidate"))?;
        assert_eq!(scene.motion.len(), 2);
        let retained = &scene.motion[0];
        assert_eq!(retained.pixels[0], [240, 200, 20]);
        assert_eq!(retained.start_tick, 0);
        assert_eq!(retained.end_tick, 32);
        // The short decoy sprite, not the absent-again or ambiguous one.
        let short = &scene.motion[1];
        assert_eq!((short.width, short.height), (1, 1));
        assert_eq!(short.pixels[0], [9, 9, 9]);
        assert_eq!(short.start_tick, 0);
        assert_eq!(short.end_tick, 8);
        assert_file_exact(&scene, &video)
    }

    #[test]
    fn tiny_work_budget_degrades_to_none() {
        let video = synthetic("moving");
        let options = SceneCompileOptions::default();
        let limits = Limits::default();
        let independent = compile(&video, &options.pixels, &limits).unwrap();
        let mut work = Work::new(64);
        let result = candidate(&video, &independent, &options.pixels, &limits, &mut work);
        // Work::charge reports every exhaustion as the shared compiler limit.
        assert!(matches!(result, Err(Error::Limit("compiler work"))));
    }

    #[test]
    fn same_input_same_bytes() -> TestResult {
        let video = synthetic("overlap");
        let options = SceneCompileOptions::default();
        let limits = Limits::default();
        let first = compile_scene(&video, &options, &limits)?;
        let second = compile_scene(&video, &options, &limits)?;
        assert_eq!(first, second);
        let first_bytes = encode_scene(&first, &encoding(&options), &limits)?;
        let second_bytes = encode_scene(&second, &encoding(&options), &limits)?;
        assert_eq!(first_bytes, second_bytes);
        let independent = compile(&video, &options.pixels, &limits)?;
        let mut first_work = Work::new(options.pixels.max_work.min(limits.max_work));
        let mut second_work = Work::new(options.pixels.max_work.min(limits.max_work));
        let first_candidate = candidate(
            &video,
            &independent,
            &options.pixels,
            &limits,
            &mut first_work,
        )?;
        let second_candidate = candidate(
            &video,
            &independent,
            &options.pixels,
            &limits,
            &mut second_work,
        )?;
        assert_eq!(first_candidate, second_candidate);
        Ok(())
    }
}
