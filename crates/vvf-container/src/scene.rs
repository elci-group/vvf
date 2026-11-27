//! Version-two finite shared-function templates and opaque translation caches.
use super::{add, count, crc32, encode, mul, parse, reserve, Budget, Reader, HEADER_BYTES, MAGIC};
use crate::subspace;
use std::mem::size_of;
use vvf_core::ChromaticLine;
use vvf_core::{
    Error, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme, Rgb, Scene,
    NO_MODULATION,
};

#[derive(Clone, Copy, Debug)]
pub struct EncodeOptions {
    pub shared_functions: bool,
    pub subspacing: bool,
}
impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            shared_functions: true,
            subspacing: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContainerStats {
    pub wire_version: u16,
    pub dictionary_entries: usize,
    pub dictionary_bytes: usize,
    pub dictionary_references: usize,
    pub motion_caches: usize,
    pub motion_bytes: usize,
    pub subspace_rows: usize,
    pub subspace_bytes: usize,
    pub modulation_curves: usize,
    pub modulation_bytes: usize,
    pub gain_knots: usize,
    pub gain_bytes: usize,
}

pub(super) struct Work {
    used: usize,
    limit: usize,
}
impl Work {
    pub(super) fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.used = add(self.used, amount)?;
        if self.used > self.limit {
            return Err(Error::Limit("scene container work"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Candidate<'a> {
    gate: &'a Gate,
    uses: usize,
}

fn delta(rgb: Rgb, reference: Rgb) -> [i16; 3] {
    std::array::from_fn(|c| i16::from(rgb[c]) - i16::from(reference[c]))
}
fn endpoint(reference: Rgb, delta: [i16; 3]) -> Result<Rgb, Error> {
    let mut rgb = [0; 3];
    for c in 0..3 {
        rgb[c] = u8::try_from(i32::from(reference[c]) + i32::from(delta[c]))
            .map_err(|_| Error::Invalid("dictionary coefficient range"))?;
    }
    Ok(rgb)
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
fn find(gate: &Gate, entries: &[Candidate<'_>], work: &mut Work) -> Result<Option<usize>, Error> {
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
fn motion_size(scene: &Scene) -> Result<usize, Error> {
    let mut bytes = 0;
    for cache in &scene.motion {
        bytes = add(
            bytes,
            add(
                24,
                add(mul(cache.pixels.len(), 4)?, mul(cache.positions.len(), 8)?)?,
            )?,
        )?;
    }
    Ok(bytes)
}

/// Choose an exact v3 SS-1 candidate only if it beats the complete v1/v2 file.
/// Sharing stores normalized functions; pixel gate ownership stays unchanged.
pub fn encode_scene(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    if let Some(gain) = &scene.gain {
        return super::gain::encode(scene, gain, options, limits);
    }
    if let Some(modulation) = &scene.modulation {
        return encode_modulated(scene, modulation, options, limits);
    }
    scene.validate(limits)?;
    encode_scene_base(scene, options, limits)
}

/// Encode only the established field/modulation/motion representation. The
/// caller has already validated any outer scene-wide gain curve.
pub(super) fn encode_scene_unvalidated(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    if let Some(modulation) = &scene.modulation {
        encode_modulated_unvalidated(scene, modulation, options, limits)
    } else {
        encode_scene_base(scene, options, limits)
    }
}

fn encode_scene_base(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut work = Work {
        used: 0,
        limit: limits.max_work,
    };
    let baseline = encode_with_models(scene, options, limits, &[], &mut work)?;
    if !options.subspacing {
        return Ok(baseline);
    }
    // Optional search must never make a valid legacy encoding fail its limits.
    let candidate = (|| {
        let planning_limits = Limits {
            max_output_bytes: limits.max_output_bytes.saturating_sub(baseline.len()),
            ..*limits
        };
        let models = subspace::plan(scene, &planning_limits, &mut work)?;
        if models.iter().all(Option::is_none) {
            return Ok(None);
        }
        let planning_bytes = mul(models.len(), size_of::<Option<ChromaticLine>>())?;
        let available = limits
            .max_output_bytes
            .saturating_sub(add(baseline.len(), planning_bytes)?);
        let bounded = Limits {
            max_output_bytes: available,
            ..*limits
        };
        let bytes = encode_with_models(scene, options, &bounded, &models, &mut work)?;
        Ok(Some(bytes))
    })();
    match candidate {
        Ok(Some(bytes)) if bytes.len() < baseline.len() => Ok(bytes),
        Ok(_) | Err(Error::Limit(_)) => Ok(baseline),
        Err(error) => Err(error),
    }
}

fn modulation_overhead(modulation: &Modulation) -> Result<(usize, usize), Error> {
    // Header, base length, curve count, assignments and outer CRC. The
    // embedded base itself is accounted separately.
    let mut bytes = add(
        HEADER_BYTES + 4 + 2 + 4,
        mul(modulation.assignments.len(), 2)?,
    )?;
    let mut work = add(modulation.curves.len(), modulation.assignments.len())?;
    for curve in &modulation.curves {
        bytes = add(bytes, add(6, mul(curve.knots.len(), 10)?)?)?;
        work = add(work, curve.knots.len())?;
    }
    Ok((bytes, work))
}

fn encode_modulated(
    scene: &Scene,
    modulation: &Modulation,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    // Reserve distinct work envelopes for validation, bounded base search,
    // and wrapper serialization instead of reusing the complete cap.
    let validation_work = limits.max_work / 3;
    scene.validate(&Limits {
        max_work: validation_work,
        ..*limits
    })?;
    encode_modulated_unvalidated(scene, modulation, options, limits)
}

fn encode_modulated_unvalidated(
    scene: &Scene,
    modulation: &Modulation,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let validation_work = limits.max_work / 3;
    let (overhead, modulation_work) = modulation_overhead(modulation)?;
    if overhead > limits.max_file_bytes || overhead > limits.max_output_bytes {
        return Err(Error::Limit("modulation encoded bytes"));
    }
    let base_limits = Limits {
        max_file_bytes: limits.max_file_bytes.saturating_sub(overhead),
        max_output_bytes: limits.max_output_bytes.saturating_sub(overhead),
        // Leave a second base-sized work envelope for embedding/CRC after
        // the bounded base encoder has finished its optional searches.
        max_work: limits
            .max_work
            .saturating_sub(add(validation_work, add(overhead, modulation_work)?)?)
            / 2,
        max_knots: limits.max_knots.saturating_sub(
            modulation
                .curves
                .iter()
                .try_fold(0, |n, curve| add(n, curve.knots.len()))?,
        ),
        ..*limits
    };
    // The base helper serializes only the field and motion records. It does
    // not dispatch on `modulation`, so using the original Scene avoids a
    // second, potentially large clone of the scene graph.
    let base = encode_scene_base(scene, options, &base_limits)?;
    if base.len() > u32::MAX as usize {
        return Err(Error::Limit("embedded base bytes"));
    }
    let length = add(base.len(), overhead)?;
    // Both the complete base and final wrapper coexist while serializing.
    if length > limits.max_file_bytes || add(base.len(), length)? > limits.max_output_bytes {
        return Err(Error::Limit("modulation output allocation"));
    }
    if add(
        validation_work,
        add(add(base.len(), length)?, modulation_work)?,
    )? > limits.max_work
    {
        return Err(Error::Limit("modulation work"));
    }
    let mut output: Vec<u8> = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&4u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    for number in [
        scene.field.width,
        scene.field.height,
        scene.field.timebase_num,
        scene.field.timebase_den,
        scene.field.frame_count,
        count(scene.field.pixels.len())?,
    ] {
        output.extend_from_slice(&number.to_le_bytes());
    }
    output.extend_from_slice(&count(base.len())?.to_le_bytes());
    output.extend_from_slice(&base);
    output.extend_from_slice(
        &u16::try_from(modulation.curves.len())
            .map_err(|_| Error::Limit("modulation dictionary entries"))?
            .to_le_bytes(),
    );
    for curve in &modulation.curves {
        output.extend_from_slice(&curve.parent.unwrap_or(NO_MODULATION).to_le_bytes());
        output.extend_from_slice(&count(curve.knots.len())?.to_le_bytes());
        for (offset, value) in &curve.knots {
            output.extend_from_slice(&offset.to_le_bytes());
            for component in value {
                output.extend_from_slice(&component.to_le_bytes());
            }
        }
    }
    for assignment in &modulation.assignments {
        output.extend_from_slice(&assignment.to_le_bytes());
    }
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    if output.len() != length {
        return Err(Error::Invalid("modulation size accounting"));
    }
    Ok(output)
}

fn encode_with_models(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    models: &[Option<ChromaticLine>],
    work: &mut Work,
) -> Result<Vec<u8>, Error> {
    let gate_count = scene
        .field
        .pixels
        .iter()
        .try_fold(0, |n, p| add(n, p.len()))?;
    work.charge(add(scene.field.pixels.len(), gate_count)?)?;
    let capacity = if options.shared_functions {
        gate_count.min(limits.max_dictionary_entries).min(65536)
    } else {
        0
    };
    if mul(capacity, size_of::<Candidate<'_>>())? > limits.max_output_bytes {
        return Err(Error::Limit("dictionary planning allocation"));
    }
    let mut entries: Vec<Candidate<'_>> = reserve(capacity)?;
    if options.shared_functions {
        for gate in scene.field.pixels.iter().flatten() {
            if !matches!(
                gate.kind,
                GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
            ) {
                continue;
            }
            if let Some(i) = find(gate, &entries, work)? {
                entries[i].uses = add(entries[i].uses, 1)?;
            } else if entries.len() < capacity {
                entries.push(Candidate { gate, uses: 1 });
            }
        }
        // Each retained entry independently recovers its definition cost.
        let mut i = 0;
        while i < entries.len() {
            let candidate = entries[i];
            if mul(candidate.uses, payload(candidate.gate)?.saturating_sub(2))?
                <= definition(candidate.gate)?
            {
                entries.remove(i);
            } else {
                i += 1;
            }
        }
    }
    let mut plain = HEADER_BYTES + 4;
    let mut savings = 0;
    for pixel in &scene.field.pixels {
        plain = add(plain, 4)?;
        for gate in pixel {
            plain = add(plain, add(12, payload(gate)?)?)?;
            if find(gate, &entries, work)?.is_some() {
                savings = add(savings, payload(gate)? - 2)?;
            }
        }
    }
    let definitions = entries
        .iter()
        .try_fold(0, |n, e| add(n, definition(e.gate)?))?;
    if savings <= definitions {
        entries.clear();
        savings = 0;
    }
    let definitions = if entries.is_empty() { 0 } else { definitions };
    let plain_v2 = add(add(plain, 8)?, motion_size(scene)?)?;
    let mut length = add(plain_v2, definitions)?
        .checked_sub(savings)
        .ok_or(Error::Limit("dictionary savings"))?;
    if !models.is_empty() {
        length = add(length, models.len())?;
        for (pixel, schedule) in scene.field.pixels.iter().enumerate() {
            if models[pixel / scene.field.width as usize].is_some() {
                for gate in schedule {
                    let colours = if find(gate, &entries, work)?.is_some() {
                        1
                    } else {
                        match &gate.kind {
                            GateKind::Constant => 1,
                            GateKind::Linear { .. } => 2,
                            GateKind::PiecewiseLinear { knots } => add(1, knots.len())?,
                            GateKind::Raw { samples } => add(1, samples.len())?,
                        }
                    };
                    length = length
                        .checked_sub(mul(colours, 2)?)
                        .ok_or(Error::Limit("chromatic savings"))?;
                }
            }
        }
        length = add(
            length,
            mul(models.iter().filter(|m| m.is_some()).count(), 9)?,
        )?;
    }
    if models.is_empty() && scene.motion.is_empty() && (entries.is_empty() || length >= plain) {
        let mut records = add(scene.field.pixels.len(), gate_count)?;
        for gate in scene.field.pixels.iter().flatten() {
            records = add(
                records,
                match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => knots.len(),
                    GateKind::Raw { samples } => samples.len(),
                    _ => 0,
                },
            )?;
        }
        work.charge(add(plain, mul(records, 2)?)?)?;
        return encode(&scene.field, limits);
    }
    if length > limits.max_file_bytes || length > limits.max_output_bytes {
        return Err(Error::Limit("scene encoded bytes"));
    }
    if !models.is_empty()
        && add(length, mul(capacity, size_of::<Candidate<'_>>())?)? > limits.max_output_bytes
    {
        return Err(Error::Limit("chromatic encoding allocation"));
    }
    work.charge(length)?;
    let mut output: Vec<u8> = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&(if models.is_empty() { 2u16 } else { 3u16 }).to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    for number in [
        scene.field.width,
        scene.field.height,
        scene.field.timebase_num,
        scene.field.timebase_den,
        scene.field.frame_count,
        count(scene.field.pixels.len())?,
    ] {
        output.extend_from_slice(&number.to_le_bytes());
    }
    subspace::write_models(&mut output, models);
    output.extend_from_slice(&count(entries.len())?.to_le_bytes());
    for entry in &entries {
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
    for (index, pixel) in scene.field.pixels.iter().enumerate() {
        let model = models
            .get(index / scene.field.width as usize)
            .copied()
            .flatten();
        output.extend_from_slice(&count(pixel.len())?.to_le_bytes());
        for gate in pixel {
            output.extend_from_slice(&gate.start.to_le_bytes());
            output.extend_from_slice(&gate.end.to_le_bytes());
            subspace::write_rgb(&mut output, gate.reference, model)?;
            if let Some(i) = find(gate, &entries, work)? {
                output.push(4);
                output.extend_from_slice(&(i as u16).to_le_bytes());
                continue;
            }
            match &gate.kind {
                GateKind::Constant => output.push(0),
                GateKind::Linear { end } => {
                    output.push(1);
                    subspace::write_rgb(&mut output, *end, model)?;
                }
                GateKind::PiecewiseLinear { knots } => {
                    output.push(2);
                    output.extend_from_slice(&count(knots.len())?.to_le_bytes());
                    for (offset, rgb) in knots {
                        output.extend_from_slice(&offset.to_le_bytes());
                        subspace::write_rgb(&mut output, *rgb, model)?;
                    }
                }
                GateKind::Raw { samples } => {
                    output.push(3);
                    output.extend_from_slice(&count(samples.len())?.to_le_bytes());
                    for rgb in samples {
                        subspace::write_rgb(&mut output, *rgb, model)?;
                    }
                }
            }
        }
    }
    output.extend_from_slice(&count(scene.motion.len())?.to_le_bytes());
    for cache in &scene.motion {
        for number in [
            cache.cache_id,
            cache.width,
            cache.height,
            cache.start_tick,
            cache.end_tick,
        ] {
            output.extend_from_slice(&number.to_le_bytes());
        }
        output.extend_from_slice(&cache.priority.to_le_bytes());
        for rgb in &cache.pixels {
            output.extend_from_slice(rgb);
        }
        for &opaque in &cache.mask {
            output.push(u8::from(opaque));
        }
        for (x, y) in &cache.positions {
            output.extend_from_slice(&x.to_le_bytes());
            output.extend_from_slice(&y.to_le_bytes());
        }
    }
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    if output.len() != length {
        return Err(Error::Invalid("scene size accounting"));
    }
    Ok(output)
}

enum Dictionary<'a> {
    Linear([i16; 3]),
    Piecewise { knots: usize, bytes: &'a [u8] },
}
fn read_delta(reader: &mut Reader<'_>) -> Result<[i16; 3], Error> {
    let mut delta = [0; 3];
    for value in &mut delta {
        let b = reader.take(2)?;
        *value = i16::from_le_bytes([b[0], b[1]]);
        if !(-255..=255).contains(value) {
            return Err(Error::Invalid("dictionary delta"));
        }
    }
    Ok(delta)
}
fn read_i32(reader: &mut Reader<'_>) -> Result<i32, Error> {
    Ok(reader.u32()? as i32)
}

pub fn parse_scene(bytes: &[u8], limits: &Limits) -> Result<Scene, Error> {
    parse_with_stats(bytes, limits).map(|(scene, _)| scene)
}
pub fn inspect_scene(bytes: &[u8], limits: &Limits) -> Result<ContainerStats, Error> {
    parse_with_stats(bytes, limits).map(|(_, stats)| stats)
}

fn parse_with_stats(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    if bytes.get(4..6) == Some(&5u16.to_le_bytes()) {
        return super::gain::parse(bytes, limits, parse_with_stats);
    }
    if bytes.get(4..6) == Some(&4u16.to_le_bytes()) {
        return parse_v4(bytes, limits);
    }
    if bytes.get(4..6) == Some(&1u16.to_le_bytes()) {
        let field = parse(bytes, limits)?;
        return Ok((
            Scene {
                field,
                modulation: None,
                gain: None,
                motion: Vec::new(),
            },
            ContainerStats {
                wire_version: 1,
                ..ContainerStats::default()
            },
        ));
    }
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("scene input bytes/work"));
    }
    if bytes.len() < 44 {
        return Err(Error::Invalid("truncated scene header"));
    }
    let end = bytes.len() - 4;
    let mut checksum = Reader {
        bytes: &bytes[end..],
        position: 0,
    };
    if crc32(&bytes[..end]) != checksum.u32()? {
        return Err(Error::Invalid("checksum"));
    }
    let mut reader = Reader {
        bytes: &bytes[..end],
        position: 0,
    };
    if reader.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    let version = reader.u16()?;
    if version != 2 && version != 3 {
        return Err(Error::Unsupported("container version"));
    }
    if reader.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let width = reader.u32()?;
    let height = reader.u32()?;
    let timebase_num = reader.u32()?;
    let timebase_den = reader.u32()?;
    let frame_count = reader.u32()?;
    let pixel_count = reader.u32()? as usize;
    if width == 0 || height == 0 || frame_count == 0 || timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("scene dimensions/timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count > limits.max_pixels
    {
        return Err(Error::Limit("scene dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count {
        return Err(Error::Invalid("pixel count"));
    }
    let mut budget = Budget {
        limits,
        bytes: 0,
        work: bytes.len(),
    };
    let mut models = Vec::new();
    let model_start = reader.position;
    if version == 3 {
        let rows = height as usize;
        if rows > reader.remaining() {
            return Err(Error::Invalid("chromatic row table"));
        }
        budget.work(rows)?;
        models = budget.allocate(rows)?;
        for _ in 0..rows {
            models.push(subspace::read_model(&mut reader)?);
        }
    }
    let model_bytes = reader.position - model_start;
    let dict_count = reader.u32()? as usize;
    if dict_count > limits.max_dictionary_entries || dict_count > 65536 {
        return Err(Error::Limit("dictionary entries"));
    }
    if mul(dict_count, 7)? > reader.remaining() {
        return Err(Error::Invalid("dictionary exceeds input"));
    }
    budget.work(dict_count)?;
    let mut dictionary = budget.allocate(dict_count)?;
    let mut knots_total = 0;
    for _ in 0..dict_count {
        dictionary.push(match reader.u8()? {
            1 => Dictionary::Linear(read_delta(&mut reader)?),
            2 => {
                let knots = reader.u32()? as usize;
                knots_total = add(knots_total, knots)?;
                if knots_total > limits.max_knots {
                    return Err(Error::Limit("dictionary knots"));
                }
                if knots < 2 || knots > frame_count as usize {
                    return Err(Error::Invalid("dictionary knot count"));
                }
                budget.work(knots)?;
                let data = reader.take(mul(knots, 10)?)?;
                let mut check = Reader {
                    bytes: data,
                    position: 0,
                };
                let mut previous = 0;
                for k in 0..knots {
                    let offset = check.u32()?;
                    let delta = read_delta(&mut check)?;
                    if (k == 0 && (offset != 0 || delta != [0; 3]))
                        || (k > 0 && offset <= previous)
                        || offset >= frame_count
                    {
                        return Err(Error::Invalid("dictionary knot topology"));
                    }
                    previous = offset;
                }
                Dictionary::Piecewise { knots, bytes: data }
            }
            _ => return Err(Error::Unsupported("dictionary function")),
        });
    }
    let dict_end = reader.position;
    if mul(pixel_count, if version == 3 { 14 } else { 16 })? > reader.remaining() {
        return Err(Error::Invalid("pixel table exceeds input"));
    }
    let mut pixels = budget.allocate(pixel_count)?;
    let mut gates_total = 0;
    let mut raw_total = 0;
    let mut references = 0;
    for index in 0..pixel_count {
        let model = models.get(index / width as usize).copied().flatten();
        let colour_bytes = if model.is_some() { 1 } else { 3 };
        let gate_count = reader.u32()? as usize;
        gates_total = add(gates_total, gate_count)?;
        if gates_total > limits.max_gates {
            return Err(Error::Limit("scene gates"));
        }
        if gate_count == 0 || mul(gate_count, 9 + colour_bytes)? > reader.remaining() {
            return Err(Error::Invalid("scene gate count"));
        }
        budget.work(gate_count)?;
        let mut gates = budget.allocate(gate_count)?;
        let mut cursor = 0;
        for _ in 0..gate_count {
            let start = reader.u32()?;
            let end = reader.u32()?;
            let reference = subspace::read_rgb(&mut reader, model)?;
            if start != cursor || end <= start || end > frame_count {
                return Err(Error::Invalid("scene gate interval"));
            }
            cursor = end;
            let len = (end - start) as usize;
            let kind = match reader.u8()? {
                0 => GateKind::Constant,
                1 => GateKind::Linear {
                    end: subspace::read_rgb(&mut reader, model)?,
                },
                2 => {
                    let count = reader.u32()? as usize;
                    knots_total = add(knots_total, count)?;
                    if knots_total > limits.max_knots {
                        return Err(Error::Limit("scene knots"));
                    }
                    if count < 2
                        || count > len
                        || mul(count, 4 + colour_bytes)? > reader.remaining()
                    {
                        return Err(Error::Invalid("scene knot count"));
                    }
                    budget.work(count)?;
                    let mut knots = budget.allocate(count)?;
                    for _ in 0..count {
                        knots.push((reader.u32()?, subspace::read_rgb(&mut reader, model)?));
                    }
                    GateKind::PiecewiseLinear { knots }
                }
                3 => {
                    let count = reader.u32()? as usize;
                    if count != len || mul(count, colour_bytes)? > reader.remaining() {
                        return Err(Error::Invalid("raw sample count"));
                    }
                    raw_total = add(raw_total, count)?;
                    budget.work(count)?;
                    let mut samples = budget.allocate(count)?;
                    for _ in 0..count {
                        samples.push(subspace::read_rgb(&mut reader, model)?);
                    }
                    GateKind::Raw { samples }
                }
                4 => {
                    let id = reader.u16()? as usize;
                    references = add(references, 1)?;
                    match dictionary
                        .get(id)
                        .ok_or(Error::Invalid("dictionary reference"))?
                    {
                        Dictionary::Linear(delta) => GateKind::Linear {
                            end: endpoint(reference, *delta)?,
                        },
                        Dictionary::Piecewise {
                            knots: count,
                            bytes,
                        } => {
                            knots_total = add(knots_total, *count)?;
                            if knots_total > limits.max_knots {
                                return Err(Error::Limit("expanded dictionary knots"));
                            }
                            if *count > len {
                                return Err(Error::Invalid("dictionary duration"));
                            }
                            budget.work(*count)?;
                            let mut knots = budget.allocate(*count)?;
                            let mut source = Reader { bytes, position: 0 };
                            for _ in 0..*count {
                                knots.push((
                                    source.u32()?,
                                    endpoint(reference, read_delta(&mut source)?)?,
                                ));
                            }
                            GateKind::PiecewiseLinear { knots }
                        }
                    }
                }
                _ => return Err(Error::Unsupported("gate operator")),
            };
            gates.push(Gate {
                start,
                end,
                reference,
                kind,
            });
        }
        if cursor != frame_count {
            return Err(Error::Invalid("incomplete pixel timeline"));
        }
        pixels.push(gates);
    }
    let motion_start = reader.position;
    let cache_count = reader.u32()? as usize;
    if cache_count > limits.max_motion_caches {
        return Err(Error::Limit("motion cache count"));
    }
    if mul(cache_count, 24)? > reader.remaining() {
        return Err(Error::Invalid("motion descriptors exceed input"));
    }
    budget.work(cache_count)?;
    let mut motion = budget.allocate(cache_count)?;
    let mut motion_work = 0;
    for _ in 0..cache_count {
        let cache_id = reader.u32()?;
        let cache_width = reader.u32()?;
        let cache_height = reader.u32()?;
        let start_tick = reader.u32()?;
        let end_tick = reader.u32()?;
        let priority = read_i32(&mut reader)?;
        if cache_width == 0 || cache_height == 0 || end_tick <= start_tick || end_tick > frame_count
        {
            return Err(Error::Invalid("motion dimensions/interval"));
        }
        let samples = mul(cache_width as usize, cache_height as usize)?;
        let ticks = (end_tick - start_tick) as usize;
        if cache_width as usize > limits.max_width
            || cache_height as usize > limits.max_height
            || samples > limits.max_pixels
        {
            return Err(Error::Limit("motion dimensions"));
        }
        if add(mul(samples, 4)?, mul(ticks, 8)?)? > reader.remaining() {
            return Err(Error::Invalid("motion payload exceeds input"));
        }
        budget.work(add(mul(samples, 2)?, ticks)?)?;
        motion_work = add(motion_work, add(mul(samples, 2)?, ticks)?)?;
        let mut pixels = budget.allocate(samples)?;
        for _ in 0..samples {
            pixels.push(reader.rgb()?);
        }
        // Vec<bool> has packed storage; conservatively charge one byte/sample.
        let mut mask: Vec<bool> = budget.allocate(samples)?;
        for _ in 0..samples {
            mask.push(match reader.u8()? {
                0 => false,
                1 => true,
                _ => return Err(Error::Invalid("motion mask value")),
            });
        }
        let mut positions = budget.allocate(ticks)?;
        for _ in 0..ticks {
            positions.push((read_i32(&mut reader)?, read_i32(&mut reader)?));
        }
        motion.push(MotionCache {
            cache_id,
            width: cache_width,
            height: cache_height,
            pixels,
            mask,
            start_tick,
            end_tick,
            positions,
            priority,
        });
    }
    if reader.remaining() != 0 {
        return Err(Error::Invalid("trailing scene bytes"));
    }
    // Validate expanded resources and their unique identity before publication.
    budget.work(add(
        add(pixel_count, gates_total)?,
        add(
            add(knots_total, raw_total)?,
            add(motion_work, mul(cache_count, cache_count)?)?,
        )?,
    )?)?;
    let scene = Scene {
        field: Programme {
            width,
            height,
            timebase_num,
            timebase_den,
            frame_count,
            pixels,
        },
        modulation: None,
        gain: None,
        motion,
    };
    scene.validate(limits)?;
    let stats = ContainerStats {
        wire_version: version,
        dictionary_entries: dict_count,
        dictionary_bytes: dict_end - HEADER_BYTES - model_bytes,
        dictionary_references: references,
        motion_caches: cache_count,
        motion_bytes: reader.position - motion_start,
        subspace_rows: models.iter().filter(|m| m.is_some()).count(),
        subspace_bytes: model_bytes,
        modulation_curves: 0,
        modulation_bytes: 0,
        gain_knots: 0,
        gain_bytes: 0,
    };
    Ok((scene, stats))
}

fn parse_v4(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("scene input bytes/work"));
    }
    if bytes.len() < HEADER_BYTES + 4 + 36 + 2 + 4 {
        return Err(Error::Invalid("truncated modulation scene"));
    }
    let payload_end = bytes.len() - 4;
    let mut trailer = Reader {
        bytes: &bytes[payload_end..],
        position: 0,
    };
    if crc32(&bytes[..payload_end]) != trailer.u32()? {
        return Err(Error::Invalid("checksum"));
    }
    let mut outer = Reader {
        bytes: &bytes[..payload_end],
        position: 0,
    };
    if outer.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if outer.u16()? != 4 {
        return Err(Error::Unsupported("container version"));
    }
    if outer.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let metadata = [
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
    ];
    let [width, height, timebase_num, timebase_den, frame_count, pixel_count_u32] = metadata;
    let pixel_count = pixel_count_u32 as usize;
    if width == 0 || height == 0 || frame_count == 0 || timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("scene dimensions/timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count > limits.max_pixels
    {
        return Err(Error::Limit("scene dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count {
        return Err(Error::Invalid("pixel count"));
    }
    let base_len = outer.u32()? as usize;
    let base_bytes = outer.take(base_len)?;
    match base_bytes.get(4..6) {
        Some(version)
            if version == 1u16.to_le_bytes()
                || version == 2u16.to_le_bytes()
                || version == 3u16.to_le_bytes() => {}
        Some(version) if version == 4u16.to_le_bytes() => {
            return Err(Error::Invalid("recursive modulation base"));
        }
        _ => return Err(Error::Unsupported("embedded base version")),
    }
    if base_bytes.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated embedded base"));
    }
    for (offset, expected) in [
        (8usize, width),
        (12, height),
        (16, timebase_num),
        (20, timebase_den),
        (24, frame_count),
        (28, pixel_count_u32),
    ] {
        let actual = u32::from_le_bytes(
            base_bytes[offset..offset + 4]
                .try_into()
                .map_err(|_| Error::Invalid("embedded base metadata"))?,
        );
        if actual != expected {
            return Err(Error::Invalid("embedded base metadata mismatch"));
        }
    }

    // Scan table counts without reserving, so allocations are bounded against
    // both the input length and the aggregate parsed-scene budget.
    let tail_start = outer.position;
    let mut scan = Reader {
        bytes: &bytes[tail_start..payload_end],
        position: 0,
    };
    let curve_count = scan.u16()? as usize;
    if curve_count > 256 || curve_count > limits.max_dictionary_entries {
        return Err(Error::Limit("modulation dictionary entries"));
    }
    if mul(curve_count, 6)? > scan.remaining() {
        return Err(Error::Invalid("modulation curve table"));
    }
    let mut total_knots = 0usize;
    for _ in 0..curve_count {
        let _parent = scan.u16()?;
        let knots = scan.u32()? as usize;
        total_knots = add(total_knots, knots)?;
        if total_knots > limits.max_knots {
            return Err(Error::Limit("modulation knots"));
        }
        if mul(knots, 10)? > scan.remaining() {
            return Err(Error::Invalid("modulation knot table"));
        }
        scan.take(mul(knots, 10)?)?;
    }
    let assignment_bytes = mul(pixel_count, 2)?;
    if scan.remaining() != assignment_bytes {
        return Err(Error::Invalid("modulation assignment table"));
    }
    let modulation_alloc = add(
        add(
            mul(curve_count, size_of::<ModulationCurve>())?,
            mul(pixel_count, size_of::<u16>())?,
        )?,
        mul(total_knots, size_of::<(u32, [i16; 3])>())?,
    )?;
    let modulation_work = add(add(curve_count, pixel_count)?, total_knots)?;
    let base_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(modulation_alloc),
        max_knots: limits.max_knots.saturating_sub(total_knots),
        // The remaining half covers the final validation of the expanded
        // base; three model passes cover scan, publication and validation.
        max_work: limits
            .max_work
            .saturating_sub(add(bytes.len(), mul(modulation_work, 3)?)?)
            / 2,
        ..*limits
    };
    let (mut scene, mut stats) = parse_with_stats(base_bytes, &base_limits)?;

    let mut table = Reader {
        bytes: &bytes[tail_start..payload_end],
        position: 0,
    };
    let _ = table.u16()?;
    let mut curves = reserve(curve_count)?;
    for _ in 0..curve_count {
        let encoded_parent = table.u16()?;
        let parent = if encoded_parent == NO_MODULATION {
            None
        } else {
            Some(encoded_parent)
        };
        let knot_count = table.u32()? as usize;
        let mut knots = reserve(knot_count)?;
        for _ in 0..knot_count {
            let offset = table.u32()?;
            let mut value = [0i16; 3];
            for component in &mut value {
                let b = table.take(2)?;
                *component = i16::from_le_bytes([b[0], b[1]]);
            }
            knots.push((offset, value));
        }
        curves.push(ModulationCurve { parent, knots });
    }
    let mut assignments = reserve(pixel_count)?;
    for _ in 0..pixel_count {
        assignments.push(table.u16()?);
    }
    if table.remaining() != 0 {
        return Err(Error::Invalid("trailing modulation bytes"));
    }
    scene.modulation = Some(Modulation {
        curves,
        assignments,
    });
    scene.validate(limits)?;
    stats.wire_version = 4;
    stats.modulation_curves = curve_count;
    stats.modulation_bytes = bytes.len().saturating_sub(base_len);
    Ok((scene, stats))
}
