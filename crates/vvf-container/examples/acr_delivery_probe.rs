// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Research-only ACR output-copy economics. Does not change codec primitives.
//! acr_delivery_probe FILE [BRICKS=8] [ROUNDS=3]
use std::collections::HashSet;
use std::fs::File;
use std::io::BufReader;
use std::sync::Arc;
use std::time::Instant;
use vvf_container::coded::acr::{Continuation, Prepared};
use vvf_container::coded::{coded_mode, decode_samples_range, is_samples_mode};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{Error, Limits, Rgb};

#[derive(Clone, Copy, PartialEq)]
enum Method {
    DirectCopy,
    DirectAlias,
    Copy,
    Alias,
    DirectLatest,
    EagerLatest,
    LazyLatest,
}
impl Method {
    fn label(self) -> &'static str {
        match self {
            Self::DirectCopy => "direct_copy",
            Self::DirectAlias => "direct_alias",
            Self::Copy => "copy",
            Self::Alias => "alias",
            Self::DirectLatest => "direct_latest",
            Self::EagerLatest => "eager_latest",
            Self::LazyLatest => "lazy_latest",
        }
    }
    fn latest(self) -> bool {
        matches!(
            self,
            Self::DirectLatest | Self::EagerLatest | Self::LazyLatest
        )
    }
    fn direct(self) -> bool {
        matches!(
            self,
            Self::DirectCopy | Self::DirectAlias | Self::DirectLatest
        )
    }
    fn single(self) -> bool {
        matches!(self, Self::DirectLatest | Self::LazyLatest)
    }
}

enum Frames {
    Copy(Vec<Vec<Rgb>>),
    Alias(Vec<Arc<[Rgb]>>),
}
struct Output {
    frames: Frames,
    copied: usize,
    held_copied: usize,
}
impl Output {
    fn new(alias: bool) -> Self {
        Self {
            frames: if alias {
                Frames::Alias(Vec::new())
            } else {
                Frames::Copy(Vec::new())
            },
            copied: 0,
            held_copied: 0,
        }
    }
    fn push(&mut self, frame: &[Rgb]) {
        self.copied += std::mem::size_of_val(frame);
        match &mut self.frames {
            Frames::Copy(v) => v.push(frame.to_vec()),
            Frames::Alias(v) => v.push(Arc::from(frame)),
        }
    }
    fn hold(&mut self) -> Result<(), Error> {
        match &mut self.frames {
            Frames::Copy(v) => {
                let frame = v.last().ok_or(Error::Invalid("ACR missing hold"))?.clone();
                let bytes = std::mem::size_of_val(frame.as_slice());
                self.copied += bytes;
                self.held_copied += bytes;
                v.push(frame);
            }
            Frames::Alias(v) => {
                let frame = v.last().ok_or(Error::Invalid("ACR missing hold"))?.clone();
                v.push(frame);
            }
        }
        Ok(())
    }
    fn replace(&mut self, index: usize, frame: &[Rgb]) -> Result<(), Error> {
        self.copied += std::mem::size_of_val(frame);
        match &mut self.frames {
            Frames::Copy(v) => v
                .get_mut(index)
                .ok_or(Error::Invalid("ACR output index"))?
                .copy_from_slice(frame),
            Frames::Alias(v) => {
                *v.get_mut(index).ok_or(Error::Invalid("ACR output index"))? = Arc::from(frame)
            }
        }
        Ok(())
    }
    fn len(&self) -> usize {
        match &self.frames {
            Frames::Copy(v) => v.len(),
            Frames::Alias(v) => v.len(),
        }
    }
    fn get(&self, index: usize) -> &[Rgb] {
        match &self.frames {
            Frames::Copy(v) => &v[index],
            Frames::Alias(v) => &v[index],
        }
    }
    /// Offline observation, not included in timings: unique live pixel payload.
    /// Arc headers, vector metadata and decoder state are reported separately.
    fn payload_bytes(&self) -> usize {
        match &self.frames {
            Frames::Copy(v) => v
                .iter()
                .map(|f| f.capacity() * std::mem::size_of::<Rgb>())
                .sum(),
            Frames::Alias(v) => {
                let mut seen = HashSet::new();
                v.iter()
                    .filter(|f| seen.insert(f.as_ptr() as usize))
                    .map(|f| std::mem::size_of_val(f.as_ref()))
                    .sum()
            }
        }
    }
}

fn geometry(bytes: &[u8], expected: [u32; 5]) -> Result<(), Error> {
    for (field, expected) in bytes
        .get(8..28)
        .ok_or(Error::Invalid("ACR child header"))?
        .chunks_exact(4)
        .zip(expected)
    {
        if u32::from_le_bytes(field.try_into().unwrap()) != expected {
            return Err(Error::Invalid("ACR geometry"));
        }
    }
    Ok(())
}

fn trial(
    source: &mut TiledFile<BufReader<File>>,
    brick: usize,
    expected: [u32; 5],
    phase: u32,
    method: Method,
    limits: &Limits,
    truth: &[Vec<Rgb>],
) -> Result<(), Error> {
    let started = Instant::now();
    let bytes = source.brick_bytes(brick, limits)?;
    geometry(&bytes, expected)?;
    let asset = Prepared::new(&bytes, limits)?;
    let first_segment = if method.latest() {
        asset.segment_count() - 1
    } else {
        0
    };
    let first_tick = asset.span(first_segment)?.0;
    let target = asset.frame_count() - 1;
    let mut out = Output::new(matches!(
        method,
        Method::DirectAlias | Method::Alias | Method::DirectLatest | Method::LazyLatest
    ));
    let mut states: Vec<Option<Continuation<'_>>> = Vec::new();
    let mut stops = Vec::new();
    let mut decoded = 0u32;
    let mut required = 0u32;
    let mut reserved = 0usize;
    for i in first_segment..asset.segment_count() {
        let (first, end) = asset.span(i)?;
        required += end - first;
        let stop = if method.direct() {
            end
        } else {
            first + (end - first).div_ceil(phase + 1)
        };
        let mut state = asset.open_compact(i)?;
        state.advance_to(stop, |tick, frame| {
            if !method.single() || tick + 1 == stop {
                out.push(frame);
            }
            Ok(())
        })?;
        decoded += stop - first;
        if !method.single() {
            for _ in stop..end {
                out.hold()?;
            }
        }
        stops.push(stop);
        if stop < end
            && reserved
                .checked_add(asset.reservation_bytes())
                .is_some_and(|n| n <= 8 << 20)
        {
            reserved += asset.reservation_bytes();
            states.push(Some(state));
        } else {
            states.push(None);
        }
    }
    let initial_ns = started.elapsed().as_nanos();
    let initial_payload = out.payload_bytes();
    let paused_bytes: usize = states
        .iter()
        .flatten()
        .map(Continuation::retained_bytes)
        .sum();
    let (mut maximum, mut sse, mut samples) = (0u8, 0u64, 0u64);
    let expected_slots = if method.single() {
        1
    } else {
        (asset.frame_count() - first_tick) as usize
    };
    if out.len() != expected_slots {
        return Err(Error::Invalid("ACR output slots"));
    }
    let quality_ticks = if method.latest() {
        target..target + 1
    } else {
        first_tick..target + 1
    };
    for tick in quality_ticks {
        let index = if method.single() {
            0
        } else {
            (tick - first_tick) as usize
        };
        for (a, b) in out.get(index).iter().zip(&truth[tick as usize]) {
            for c in 0..3 {
                let d = a[c].abs_diff(b[c]);
                maximum = maximum.max(d);
                sse += u64::from(d).pow(2);
                samples += 1;
            }
        }
    }
    let correction = Instant::now();
    if !method.direct() {
        for offset in 0..states.len() {
            let segment = first_segment + offset;
            let (_, end) = asset.span(segment)?;
            let stop = stops[offset];
            if stop == end {
                continue;
            }
            let mut state = match states[offset].take() {
                Some(s) => s,
                None => asset.open_compact(segment)?,
            };
            decoded += end - state.next_tick();
            state.advance_to(end, |tick, frame| {
                if tick >= stop && (!method.single() || tick == target) {
                    let index = if method.single() {
                        0
                    } else {
                        (tick - first_tick) as usize
                    };
                    out.replace(index, frame)?;
                }
                Ok(())
            })?;
        }
    }
    let refine_ns = if method.direct() {
        0
    } else {
        correction.elapsed().as_nanos()
    };
    let ticks = if method.latest() {
        target..target + 1
    } else {
        first_tick..target + 1
    };
    for tick in ticks {
        let index = if method.single() {
            0
        } else {
            (tick - first_tick) as usize
        };
        if out.get(index) != truth[tick as usize] {
            return Err(Error::Invalid("ACR output mismatch"));
        }
    }
    println!("{}\t{}\t{phase}\t{initial_ns}\t{refine_ns}\t{decoded}\t{required}\t{initial_payload}\t{}\t{}\t{paused_bytes}\t{maximum}\t{sse}\t{samples}\ttrue",
        method.label(), if method.latest() { "latest" } else { "replay" }, out.copied, out.held_copied);
    Ok(())
}

fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .get(1)
        .ok_or(Error::Invalid("acr_delivery_probe FILE [BRICKS] [ROUNDS]"))?;
    let number = |i: usize, default: usize| -> Result<usize, Error> {
        args.get(i).map_or(Ok(default), |v| {
            v.parse().map_err(|_| Error::Invalid("ACR number"))
        })
    };
    let (selected, rounds) = (number(2, 8)?, number(3, 3)?);
    if selected == 0 || selected > 1024 || rounds == 0 || rounds > 100 {
        return Err(Error::Limit("ACR experiment size"));
    }
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let mut source = TiledFile::open(
        BufReader::new(File::open(path).map_err(|e| Error::Io(e.to_string()))?),
        &limits,
    )?;
    let plan = source.plan();
    let n = selected.min(plan.brick_count());
    let mut bricks: Vec<_> = (0..n).map(|i| i * plan.brick_count() / n).collect();
    if let Some(largest) = (0..plan.brick_count()).max_by_key(|&b| source.index().brick_bytes(b)) {
        bricks.push(largest);
    }
    bricks.sort_unstable();
    bricks.dedup();
    println!("brick\tround\tmethod\tcontract\tphase\tinitial_ns\trefine_ns\tdecoded_frames\trequired_frames\tinitial_payload_bytes\tcopied_bytes\theld_copied_bytes\tpaused_bytes\tmax_error\tsse\tsamples\tfinal_exact");
    for brick in bricks {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let (num, den) = source.timebase();
        let expected = [rect.width, rect.height, num, den, end - start];
        let bytes = source.brick_bytes(brick, &limits)?;
        let mode = coded_mode(&bytes).unwrap_or("native");
        if !is_samples_mode(mode) || mode.contains("shift") {
            continue;
        }
        geometry(&bytes, expected)?;
        let estimate = rect
            .pixels()
            .checked_mul((end - start) as usize)
            .and_then(|n| n.checked_mul(6))
            .and_then(|n| n.checked_add(8 << 20))
            .and_then(|n| {
                rect.pixels()
                    .checked_mul(128)
                    .and_then(|s| n.checked_add(s))
            })
            .and_then(|n| bytes.len().checked_mul(2).and_then(|s| n.checked_add(s)))
            .and_then(|n| n.checked_add(16 << 20))
            .ok_or(Error::Limit("ACR memory overflow"))?;
        if estimate > limits.max_output_bytes {
            return Err(Error::Limit("ACR experiment memory"));
        }
        let mut truth = Vec::new();
        decode_samples_range(&bytes, 0, end - start, &limits, |_, f| {
            truth.push(f.to_vec());
            Ok(())
        })?;
        drop(bytes);
        let cases = [
            (0, Method::DirectCopy),
            (0, Method::DirectAlias),
            (1, Method::Copy),
            (2, Method::Copy),
            (1, Method::Alias),
            (2, Method::Alias),
            (0, Method::DirectLatest),
            (1, Method::EagerLatest),
            (2, Method::EagerLatest),
            (1, Method::LazyLatest),
            (2, Method::LazyLatest),
        ];
        for round in 0..rounds {
            for offset in 0..cases.len() {
                let (phase, method) = cases[(offset + round) % cases.len()];
                print!("{brick}\t{round}\t");
                trial(&mut source, brick, expected, phase, method, &limits, &truth)?;
            }
        }
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("acr_delivery_probe: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn held_images_share_immutable_pixels_and_refinement_does_not_change_other_ticks() {
        let mut output = Output::new(true);
        output.push(&[[1, 2, 3]; 4]);
        output.hold().unwrap();
        output.hold().unwrap();
        assert_eq!(output.payload_bytes(), 12);
        assert_eq!(output.held_copied, 0);
        if let Frames::Alias(v) = &output.frames {
            assert!(Arc::ptr_eq(&v[0], &v[1]));
        }
        output.replace(1, &[[9, 8, 7]; 4]).unwrap();
        assert_eq!(output.get(0), &[[1, 2, 3]; 4]);
        assert_eq!(output.get(2), output.get(0));
        assert_eq!(output.get(1), &[[9, 8, 7]; 4]);
        assert_eq!(output.payload_bytes(), 24);
    }
    #[test]
    fn eager_and_shared_outputs_match_but_only_eager_copies_held_pixels() {
        let mut eager = Output::new(false);
        let mut shared = Output::new(true);
        for output in [&mut eager, &mut shared] {
            output.push(&[[12; 3]; 5]);
            for _ in 0..5 {
                output.hold().unwrap();
            }
        }
        for tick in 0..6 {
            assert_eq!(eager.get(tick), shared.get(tick));
        }
        assert_eq!(eager.held_copied, 75);
        assert_eq!(shared.held_copied, 0);
        assert!(shared.hold().is_ok());
        assert!(Output::new(true).hold().is_err());
    }
}
