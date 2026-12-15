// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Wall time of one constant brick through the canonical container and decoder.
//!
//! The brick is a legal plan edge and window: one constant tile, encoded with
//! [`vvf_container::encode`], parsed, and reconstructed with
//! [`vvf_decoder::Decoder::decode_sequence`]. The clock is [`std::time::Instant`].
//! Hardware performance counters are not read. A constant field is the cheap
//! end of reconstruction. It is not a samples-coded brick and not a 4K file.
//!
//! Native time is one warm decode of the whole window. Replay time is another
//! warm decode plus a comparison of every sample. Transfer is not included.

use std::hint::black_box;
use std::time::Instant;

use vvf_core::tiled::{PLAN_TILE_EDGES, PLAN_WINDOWS};
use vvf_core::{Gate, GateKind, Limits, Programme, Rgb};
use vvf_decoder::Decoder;

use crate::Error;

/// Largest sample count (`edge × edge × frames`) this clock will reconstruct.
pub const MAX_CLOCK_SAMPLES: u64 = 262_144;

/// At most this many timed repeats in one call.
pub const MAX_REPEATS: u32 = 31;

/// One constant brick and the medians of its warm decode and its exact replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub edge: u32,
    pub frames: u32,
    pub samples: u64,
    /// Bytes of the native scene file, including its CRC trailer.
    pub container_bytes: u64,
    /// Uncompressed RGB8 bytes of the reconstructed window.
    pub raw_bytes: u64,
    /// Median nanoseconds of one warm `decode_sequence` over the window.
    pub native_ns: u64,
    /// `max - min` of the native observations.
    pub native_spread_ns: u64,
    /// Median nanoseconds of one warm decode plus a compare of every sample.
    pub replay_ns: u64,
    /// `max - min` of the replay observations.
    pub replay_spread_ns: u64,
    /// Median nanoseconds of comparing the oracle to itself. No decode.
    pub compare_ns: u64,
    pub repeats: u32,
}

impl Clock {
    /// Replay took strictly more wall time than the native decode.
    pub fn replay_exceeds_native(self) -> bool {
        self.replay_ns > self.native_ns
    }

    /// Native nanoseconds minus replay nanoseconds. Network cost is absent.
    /// A gain would require a strictly positive result.
    pub fn replay_net_ns(self) -> i128 {
        i128::from(self.native_ns) - i128::from(self.replay_ns)
    }

    /// The median replay was faster than the native decode by more than the
    /// combined spread of the two series. One noisy inversion is not a gain.
    pub fn resolved_gain(self) -> bool {
        let spread = i128::from(self.native_spread_ns.saturating_add(self.replay_spread_ns));
        self.replay_net_ns() > spread
    }
}

/// Encode, parse, and time a constant brick.
///
/// `edge` must be one of the planner's tile edges and `frames` one of its
/// windows. `repeats` is the number of warm observations behind each median.
/// Native and replay alternate which one runs first. One discarded call
/// precedes each series. The compare series walks two distinct decodes.
pub fn time_constant_brick(
    edge: u32,
    frames: u32,
    fill: Rgb,
    repeats: u32,
) -> Result<Clock, Error> {
    if !PLAN_TILE_EDGES.contains(&edge) || !PLAN_WINDOWS.contains(&frames) {
        return Err(Error::Invalid("LANA brick"));
    }
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA brick"));
    }
    let samples = u64::from(edge)
        .checked_mul(u64::from(edge))
        .and_then(|pixels| pixels.checked_mul(u64::from(frames)))
        .ok_or(Error::Limit("LANA brick"))?;
    if samples > MAX_CLOCK_SAMPLES {
        return Err(Error::Limit("LANA brick"));
    }
    let bytes = container_bytes(edge, frames, fill)?;
    let scene = vvf_container::parse_scene(&bytes, &Limits::default()).map_err(from_core)?;
    let decoder = Decoder::new_scene(scene, Limits::default()).map_err(from_core)?;
    let oracle = decoder.decode_sequence(0, frames).map_err(from_core)?;
    confirm(&oracle, edge, frames, fill, samples)?;
    // A second decode, not a clone of `oracle`: comparing a buffer with itself
    // is visible to the optimiser and does not walk the samples.
    let other = decoder.decode_sequence(0, frames).map_err(from_core)?;
    confirm(&other, edge, frames, fill, samples)?;
    let (native, replay) = paired(
        repeats,
        || {
            let video = decoder.decode_sequence(0, frames).map_err(from_core)?;
            Ok(black_box(
                video
                    .frames
                    .first()
                    .and_then(|frame| frame.first().copied()),
            ))
        },
        || {
            let video = decoder.decode_sequence(0, frames).map_err(from_core)?;
            Ok(black_box(same_video(&oracle, &video)))
        },
    )?;
    let compare = median_ns(repeats, || Ok(black_box(same_video(&oracle, &other))))?;
    Ok(Clock {
        edge,
        frames,
        samples,
        container_bytes: u64::try_from(bytes.len()).map_err(|_| Error::Limit("LANA brick"))?,
        raw_bytes: samples.checked_mul(3).ok_or(Error::Limit("LANA brick"))?,
        native_ns: native.median,
        native_spread_ns: native.spread,
        replay_ns: replay.median,
        replay_spread_ns: replay.spread,
        compare_ns: compare.median,
        repeats,
    })
}

struct Span {
    median: u64,
    spread: u64,
}

fn container_bytes(edge: u32, frames: u32, fill: Rgb) -> Result<Vec<u8>, Error> {
    let count = usize::try_from(
        u64::from(edge)
            .checked_mul(u64::from(edge))
            .ok_or(Error::Limit("LANA brick"))?,
    )
    .map_err(|_| Error::Limit("LANA brick"))?;
    let gate = Gate {
        start: 0,
        end: frames,
        reference: fill,
        kind: GateKind::Constant,
    };
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA brick"))?;
    for _ in 0..count {
        pixels.push(vec![gate.clone()]);
    }
    let programme = Programme {
        width: edge,
        height: edge,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: frames,
        pixels,
    };
    vvf_container::encode(&programme, &Limits::default()).map_err(from_core)
}

fn confirm(
    video: &vvf_core::Video,
    edge: u32,
    frames: u32,
    fill: Rgb,
    samples: u64,
) -> Result<(), Error> {
    if video.width != edge || video.height != edge || video.frames.len() != frames as usize {
        return Err(Error::Invalid("LANA brick"));
    }
    let mut seen = 0u64;
    for frame in &video.frames {
        for pixel in frame {
            if *pixel != fill {
                return Err(Error::Invalid("LANA brick"));
            }
            seen = seen.checked_add(1).ok_or(Error::Limit("LANA brick"))?;
        }
    }
    if seen != samples {
        return Err(Error::Invalid("LANA brick"));
    }
    Ok(())
}

fn same_video(oracle: &vvf_core::Video, candidate: &vvf_core::Video) -> bool {
    oracle.width == candidate.width
        && oracle.height == candidate.height
        && oracle.frames.len() == candidate.frames.len()
        && oracle
            .frames
            .iter()
            .zip(&candidate.frames)
            .all(|(left, right)| left == right)
}

fn paired<T, U>(
    repeats: u32,
    mut native: impl FnMut() -> Result<T, Error>,
    mut replay: impl FnMut() -> Result<U, Error>,
) -> Result<(Span, Span), Error> {
    let _ = native()?;
    let _ = replay()?;
    let mut native_ns = Vec::new();
    let mut replay_ns = Vec::new();
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA brick"))?;
    native_ns
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA brick"))?;
    replay_ns
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA brick"))?;
    for index in 0..repeats {
        if index % 2 == 0 {
            native_ns.push(elapsed(&mut native)?);
            replay_ns.push(elapsed(&mut replay)?);
        } else {
            replay_ns.push(elapsed(&mut replay)?);
            native_ns.push(elapsed(&mut native)?);
        }
    }
    Ok((span(native_ns)?, span(replay_ns)?))
}

fn elapsed<T>(once: &mut impl FnMut() -> Result<T, Error>) -> Result<u64, Error> {
    let started = Instant::now();
    let value = once()?;
    let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    black_box(value);
    Ok(nanos)
}

fn span(mut samples: Vec<u64>) -> Result<Span, Error> {
    if samples.is_empty() {
        return Err(Error::Invalid("LANA brick"));
    }
    samples.sort_unstable();
    let median = samples[samples.len() / 2];
    let spread = samples[samples.len() - 1].saturating_sub(samples[0]);
    Ok(Span { median, spread })
}

fn median_ns<T>(repeats: u32, mut once: impl FnMut() -> Result<T, Error>) -> Result<Span, Error> {
    let _ = once()?;
    let mut samples = Vec::new();
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA brick"))?;
    samples
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA brick"))?;
    for _ in 0..repeats {
        samples.push(elapsed(&mut once)?);
    }
    span(samples)
}

fn from_core(error: vvf_core::Error) -> Error {
    match error {
        vvf_core::Error::Limit(_) => Error::Limit("LANA brick"),
        vvf_core::Error::Invalid(_) | vvf_core::Error::Unsupported(_) | vvf_core::Error::Io(_) => {
            Error::Invalid("LANA brick")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admit::Evidence;
    use crate::drive::{
        run, BlockPlan, CostModel, ExternalPolicy, NativeLane, Plan, Quote, Response,
    };
    use crate::legology::Budget;
    use crate::orchestrator::Orchestrator;
    use crate::returns::{FidelityContract, ReturnForm, TrustPolicy};
    use crate::rev::{Membership, Participant};
    use crate::PPM;

    #[test]
    fn a_constant_brick_replay_takes_longer_than_its_native_decode() {
        let clock = time_constant_brick(64, 8, [12, 34, 56], 31).unwrap();
        if std::env::var_os("LANA_BRICK_PRINT").is_some() {
            eprintln!(
                "brick edge={} frames={} samples={} container={} raw={} native_ns={} native_spread={} replay_ns={} replay_spread={} compare_ns={} net={}",
                clock.edge,
                clock.frames,
                clock.samples,
                clock.container_bytes,
                clock.raw_bytes,
                clock.native_ns,
                clock.native_spread_ns,
                clock.replay_ns,
                clock.replay_spread_ns,
                clock.compare_ns,
                clock.replay_net_ns()
            );
        }
        assert_eq!(clock.edge, 64);
        assert_eq!(clock.frames, 8);
        assert_eq!(clock.samples, 32_768);
        assert_eq!(clock.raw_bytes, 98_304);
        // 32-byte header, 4-byte CRC, and 16 bytes for each pixel's constant gate.
        assert_eq!(clock.container_bytes, 36 + 16 * 64 * 64);
        assert!(clock.native_ns > 0);
        assert!(clock.replay_ns > 0);
        assert!(clock.compare_ns > 0);
        assert!(!clock.resolved_gain());

        let mut host = Orchestrator::new(
            &[Vec::new()],
            vec![Participant {
                id: 1,
                membership: Membership::Participating,
                headroom_ppm: PPM,
                min_headroom_ppm: 0,
                quota: 1,
                in_flight: 0,
            }],
            FidelityContract::Exact,
            TrustPolicy::RefuseVerification,
            u64::MAX,
        )
        .unwrap();
        let costs = CostModel {
            work_per_payload_byte_ppm: 0,
            retention_per_payload_byte_ppm: 0,
            orchestration_per_offer: 0,
            orchestration_per_decision: 0,
        };
        let report = run(
            &mut host,
            Plan {
                blocks: &[BlockPlan {
                    native_compute: clock.native_ns,
                    quotes: vec![Quote {
                        form: ReturnForm::Pixels,
                        payload_bytes: clock.container_bytes,
                        compute_saving: clock.native_ns,
                        evidence: Evidence {
                            form: ReturnForm::Pixels,
                            fidelity_ok: true,
                            integrity_ok: true,
                            before_deadline: true,
                            resource_cost: clock.replay_ns,
                        },
                        response: Response::Deliver,
                    }],
                }],
                budget: Budget {
                    max_bytes: clock.container_bytes,
                    min_saving_per_byte_ppm: 0,
                },
                costs: &costs,
                lane: NativeLane::Cpu,
                external: ExternalPolicy::Lana,
            },
        )
        .unwrap();
        assert!(report.frame_admitted);
        assert_eq!(report.lana_blocks, 1);
        assert_eq!(report.avoided_work, clock.native_ns);
        assert_eq!(report.verification_work, clock.replay_ns);
        assert_eq!(report.transfer_work, 0);
        assert_eq!(report.orchestration_work, 0);
        assert_eq!(report.net_saving().unwrap(), clock.replay_net_ns());
        assert!(!clock.resolved_gain());
    }

    #[test]
    fn edges_outside_the_plan_and_oversized_windows_are_refused() {
        assert!(matches!(
            time_constant_brick(32, 8, [0; 3], 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_constant_brick(64, 3, [0; 3], 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_constant_brick(64, 8, [0; 3], 0),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_constant_brick(256, 64, [0; 3], 1),
            Err(Error::Limit(_))
        ));
    }
}
