// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Deterministic gate corpora and the Phase A economic gate for SSP
//! cross-shot sharing (VVF-SSP-001 §4, phase P1 entry measurement).
//!
//! Boundaries:
//! - Exact recurrence is synthetic and exact by construction: the generator
//!   emits bit-identical plate samples by reusing one LCG field, so
//!   `gate_exact=PASS` is a structural property asserted by unit tests, not
//!   a coder measurement.
//! - Reuse is lossless only: every economic number comes from the real
//!   version 13 samples coder ([`vvf_container::coded::encode_samples`]) on
//!   whole frames; nothing perceptual or lossy is measured.
//! - The gate does not prove real-footage savings: it checks whether a
//!   corpus with exact recurrence clears the directive's 10% entry bar, and
//!   whether an equal-layout control with independent samples does not.
//! - Tier 0 thumbnail distances are screening estimates only: they order
//!   candidate foundations but never decide admission; admission and every
//!   logged byte count come from the real coder.
//!
//! Measurement framing (per the approved Phase A plan): the independent
//! baseline is cut-aware keyed v13 (VVF-TD-004 phase 4) — every shot is a
//! complete keyed segment with fresh models and an intra first frame, so the
//! baseline never pays samples mode's cross-cut penalty. The candidate is
//! the implementable primed segment: fresh models with the shot's first
//! frame predicted temporally from a retained foundation frame's samples,
//! measured without a primed coder as `|code(R ++ F)| - |code(R)|` (real
//! bytes, [`crate::ssp_probe`]'s two-call technique with the foundation
//! frame prepended). Both logged numbers per shot come from that same
//! two-call measurement, because the plan's two notations (`|code(R,F)| -
//! |code(R)|` and `|code(R ++ F)| - |code(R)|`) reduce to the same two real
//! encode calls; the gate uses `primed_impl`, the conservative implementable
//! bound.
//!
//! Whole-file accounting: `independent_total` models a real keyed v13 file
//! exactly (45-byte file framing + per-shot segment payloads + one 16-byte
//! index entry per shot + 8-byte index trailer); `ssp_total` adds the
//! analytic v14 wrapper overhead (40-byte header + 24-byte shot index entry
//! per shot + 16-byte trailer) on top of each shot's admitted primed cost or
//! its today cost. Savings are computed in integer basis points.
use crate::ssp_probe::{candidates, detect_cuts, mad, shots as probe_shots, Candidate};
use std::cmp::Ordering;
use vvf_container::coded::encode_samples;
use vvf_core::{Error, Limits, Rgb, Video};

/// Gate corpus names, in reporting order.
pub const CORPORA: [&str; 4] = [
    "ssp-broadcast",
    "ssp-slides",
    "ssp-mixed",
    "ssp-independent",
];

/// The negative control: identical grammar and layout, unrelated samples.
const CONTROL: &str = "ssp-independent";

const WIDTH: u32 = 128;
const HEIGHT: u32 = 72;
const FPS: u32 = 24;
const FRAMES_PER_SHOT: usize = 24;
/// Top ticker band (rows `0..TICKER_ROWS`).
const TICKER_ROWS: usize = 8;
/// Bottom banner band (rows `HEIGHT - BANNER_ROWS..HEIGHT`).
const BANNER_ROWS: usize = 20;

/// Scripted shot ranges (half-open), shared by every corpus.
const SHOTS: &[(usize, usize)] = &[
    (0, 24),
    (24, 48),
    (48, 72),
    (72, 96),
    (96, 120),
    (120, 144),
    (144, 168),
    (168, 192),
];

/// Version 13 file framing around a samples payload: 32-byte header, one
/// mode byte, u64 payload length, CRC32 (`coded.rs` `FRAMING_BYTES`).
const V13_FRAMING: usize = 45;
/// Keyed v13 index entry per segment (`coded.rs` `INDEX_ENTRY_BYTES`).
const V13_INDEX_ENTRY: usize = 16;
/// Keyed v13 index trailer (`coded.rs` `INDEX_TRAILER_BYTES`).
const V13_INDEX_TRAILER: usize = 8;
/// Analytic v14 wrapper overhead per the Phase A plan.
const V14_HEADER: usize = 40;
const V14_SHOT_INDEX_ENTRY: usize = 24;
const V14_TRAILER: usize = 16;

/// Directive §14 candidate horizons (probe rules): streaming 5 s, balanced
/// 120 s, archival; at most 4 candidates per shot per horizon.
const HORIZONS: [usize; 3] = [5 * FPS as usize, 120 * FPS as usize, usize::MAX];
const PER_HORIZON: usize = 4;
/// Probe cut detector and screening parameters (`examples/ssp_probe.rs`).
const CUT_ABSOLUTE: f64 = 12.0;
const CUT_RATIO: f64 = 3.0;
const CUT_WINDOW: usize = 6;
const MIN_SHOT: usize = 3;
const SCREEN_STEP: usize = 6;

/// The directive's entry bar and the control bound, in basis points:
/// entry needs a whole-file saving of at least 10%; the control must save
/// less than 1%.
const ENTRY_BP: i64 = 1_000;
const CONTROL_BP: i64 = 100;
/// G-BREADTH: at least this many admitted shots, each saving at least 10%.
const BREADTH_ADMITTED: usize = 5;

/// The corpus a gate row belongs to and everything the harness measured.
#[derive(Clone, Debug, PartialEq)]
pub struct GateRow {
    pub shot: usize,
    /// Keyed-v13 segment bytes the shot costs alone (today).
    pub today: usize,
    /// Intra bytes of the shot's first frame (the cut frame).
    pub intra: usize,
    /// Probe-style two-call delta with the chosen foundation.
    pub primed_two_call: Option<usize>,
    /// Conservative implementable bound; the gate's decision number.
    pub primed_impl: Option<usize>,
    pub admitted: bool,
    /// Presentation index of the chosen foundation frame.
    pub foundation: Option<usize>,
    /// Per-shot saving in basis points (admitted shots only).
    pub saving_bp: Option<i64>,
}

/// The complete gate measurement for one corpus.
#[derive(Clone, Debug, PartialEq)]
pub struct GateReport {
    pub corpus: String,
    pub control: bool,
    pub rows: Vec<GateRow>,
    pub independent_total: usize,
    pub ssp_total: usize,
    pub saving_bp: i64,
    pub gate_entry: bool,
    pub gate_control: bool,
    pub gate_breadth: bool,
    /// Admitted shots with a per-shot saving of at least 10%.
    pub breadth_shots: usize,
}

impl GateReport {
    /// The corpus's overall verdict: a positive corpus must clear the entry
    /// bar and breadth; the control must stay under 1%.
    pub fn gate(&self) -> bool {
        if self.control {
            self.gate_control
        } else {
            self.gate_entry && self.gate_breadth
        }
    }
}

/// Deterministic hash-field generator in the style of the existing `noise`
/// fixture (integer-only; a function of coordinates and seed, so recurring
/// elements recur bit-exactly by construction).
fn lcg(x: u32, y: u32, seed: u32) -> Rgb {
    let v = seed
        .wrapping_add(y.wrapping_mul(4_096))
        .wrapping_add(x)
        .wrapping_mul(747_796_405)
        .wrapping_add(2_891_336_453);
    let z = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277_803_737);
    let z = (z >> 22) ^ z;
    [z as u8, (z >> 8) as u8, (z >> 16) as u8]
}

/// One frame from the broadcast layout: ticker band, plate, banner band.
fn layout_frame(plate_seed: u32, ticker_seed: u32, banner_seed: u32) -> Vec<Rgb> {
    let mut frame = Vec::with_capacity(WIDTH as usize * HEIGHT as usize);
    for y in 0..HEIGHT as usize {
        let seed = if y < TICKER_ROWS {
            ticker_seed
        } else if y < HEIGHT as usize - BANNER_ROWS {
            plate_seed
        } else {
            banner_seed
        };
        for x in 0..WIDTH {
            frame.push(lcg(x, y as u32, seed));
        }
    }
    frame
}

/// A full-frame slide: the slide seed fills every row (so recurring slides
/// recur bit-exactly as whole frames).
fn slide_frame(seed: u32) -> Vec<Rgb> {
    let mut frame = Vec::with_capacity(WIDTH as usize * HEIGHT as usize);
    for y in 0..HEIGHT as usize {
        for x in 0..WIDTH {
            frame.push(lcg(x, y as u32, seed));
        }
    }
    frame
}

/// An animated chart frame: the plate rows carry a per-shot LCG field with a
/// six-pixel highlight bar sweeping three pixels per frame (per-frame change
/// stays far below the cut threshold); the bands are per-shot LCG content.
fn chart_frame(chart_seed: u32, ticker_seed: u32, banner_seed: u32, t: usize) -> Vec<Rgb> {
    let bar_seed = chart_seed ^ 0x5555_5555;
    let bar_at = (t * 3) as u32;
    let mut frame = Vec::with_capacity(WIDTH as usize * HEIGHT as usize);
    for y in 0..HEIGHT as usize {
        let plate = y >= TICKER_ROWS && y < HEIGHT as usize - BANNER_ROWS;
        for x in 0..WIDTH {
            let seed = if plate {
                let in_bar = x >= bar_at && x < bar_at + 6;
                if in_bar {
                    bar_seed
                } else {
                    chart_seed
                }
            } else if y < TICKER_ROWS {
                ticker_seed
            } else {
                banner_seed
            };
            frame.push(lcg(x, y as u32, seed));
        }
    }
    frame
}

/// The frame of `shot` at local time `t` under `name`'s recurrence grammar.
fn corpus_frame(name: &str, shot: usize, t: usize) -> Vec<Rgb> {
    let ticker = 0x1000_0000 + shot as u32;
    let banner = 0x2000_0000 + shot as u32;
    match name {
        // One background plate seed corpus-wide (bit-exact in shots 0, 3, 6
        // among all others); shots differ only in their bands.
        "ssp-broadcast" => layout_frame(0x6000_0000, ticker, banner),
        // Slides recur as whole frames at shots 0 and 5; interleaved shots
        // are animated charts.
        "ssp-slides" => {
            if shot == 0 || shot == 5 {
                slide_frame(0x7000_0000)
            } else {
                chart_frame(0x3000_0000 + shot as u32, ticker, banner, t)
            }
        }
        // Half recurring (shots 0..3 share one plate), half independent.
        "ssp-mixed" => {
            let plate = if shot < 4 {
                0x6100_0000
            } else {
                0x4000_0000 + shot as u32
            };
            layout_frame(plate, ticker, banner)
        }
        // Negative control: every plate occurrence uses an independent seed.
        "ssp-independent" => layout_frame(0x5000_0000 + shot as u32, ticker, banner),
        _ => Vec::new(),
    }
}

/// The scripted half-open shot ranges of a gate corpus (empty for unknown
/// names).
pub fn ssp_corpus_shots(name: &str) -> &'static [(usize, usize)] {
    if CORPORA.contains(&name) {
        SHOTS
    } else {
        &[]
    }
}

/// A deterministic gate corpus: 128x72 px, 24 ticks/second, 8 scripted
/// shots of 24 frames (192 frames), LCG noise throughout so intra cost is
/// realistic.
pub fn ssp_corpus(name: &str) -> Result<Video, Error> {
    let ranges = ssp_corpus_shots(name);
    if ranges.is_empty() {
        return Err(Error::Unsupported("ssp corpus"));
    }
    let mut frames = Vec::with_capacity(ranges.len() * FRAMES_PER_SHOT);
    for (s, &(start, end)) in ranges.iter().enumerate() {
        debug_assert_eq!(end - start, FRAMES_PER_SHOT);
        for t in start..end {
            frames.push(corpus_frame(name, s, t - start));
        }
    }
    Ok(Video {
        width: WIDTH,
        height: HEIGHT,
        timebase_num: 1,
        timebase_den: FPS,
        frames,
    })
}

/// Whole-frame thumbnails as the probe sees them: raw RGB24 bytes.
fn thumbnails(video: &Video) -> Vec<Vec<u8>> {
    video
        .frames
        .iter()
        .map(|frame| frame.iter().flatten().copied().collect())
        .collect()
}

/// Probe Tier 0 screening for a corpus: cuts from consecutive-frame
/// differences, scripted shot ranges, and per shot the closest earlier
/// frames inside each horizon (at most 4 per horizon, deduplicated, sorted
/// by `(distance, frame)`). Foundations only come from earlier shots.
pub fn corpus_candidates(name: &str) -> Result<Vec<Vec<Candidate>>, Error> {
    let video = ssp_corpus(name)?;
    let thumbs = thumbnails(&video);
    let byte_thumbs: Vec<&[u8]> = thumbs.iter().map(Vec::as_slice).collect();
    let diffs: Vec<f64> = std::iter::once(0.0)
        .chain((1..byte_thumbs.len()).map(|t| mad(byte_thumbs[t - 1], byte_thumbs[t])))
        .collect();
    let cuts = detect_cuts(&diffs, CUT_ABSOLUTE, CUT_RATIO, CUT_WINDOW, MIN_SHOT);
    let ranges = probe_shots(&cuts, video.frames.len());
    if ranges != ssp_corpus_shots(name) {
        return Err(Error::Invalid("ssp corpus cuts"));
    }
    Ok(candidates(
        &byte_thumbs,
        &ranges,
        &HORIZONS,
        PER_HORIZON,
        SCREEN_STEP,
    ))
}

/// Real v13 file bytes for the given frames through `encode_samples`.
fn coded_bytes(frames: &[&[Rgb]], limits: &Limits) -> Result<usize, Error> {
    let video = Video {
        width: WIDTH,
        height: HEIGHT,
        timebase_num: 1,
        timebase_den: FPS,
        frames: frames.iter().map(|f| f.to_vec()).collect(),
    };
    Ok(encode_samples(&video, limits)?.len())
}

/// A shot coded alone as a complete keyed v13 segment: fresh models, first
/// frame intra. Returned as segment payload bytes (file framing removed), so
/// whole-file framing is accounted exactly once per total.
pub fn shot_today(video: &Video, range: (usize, usize), limits: &Limits) -> Result<usize, Error> {
    let slice: Vec<&[Rgb]> = video.frames[range.0..range.1]
        .iter()
        .map(Vec::as_slice)
        .collect();
    Ok(coded_bytes(&slice, limits)? - V13_FRAMING)
}

/// The shot's first frame coded intra alone (the cut-frame cost).
pub fn frame_intra(video: &Video, frame: usize, limits: &Limits) -> Result<usize, Error> {
    let alone = [video.frames[frame].as_slice()];
    Ok(coded_bytes(&alone, limits)? - V13_FRAMING)
}

/// The implementable primed cost of `shot_range` given the retained
/// foundation frame, in real bytes: `|code(R ++ F)| - |code(R)|`. The
/// foundation is prepended to the shot's frames in one samples-mode encode,
/// so the shot's first frame is predicted temporally from the foundation
/// (fresh models at segment start); the foundation's own standalone cost is
/// subtracted.
pub fn primed_bytes(
    video: &Video,
    foundation: usize,
    range: (usize, usize),
    limits: &Limits,
) -> Result<usize, Error> {
    let reference = video.frames[foundation].as_slice();
    let mut list = vec![reference];
    list.extend(video.frames[range.0..range.1].iter().map(Vec::as_slice));
    Ok(coded_bytes(&list, limits)? - coded_bytes(&[reference], limits)?)
}

/// Whole-file totals per the Phase A plan: a real keyed v13 file against an
/// analytically framed v14 wrapper. Savings in integer basis points.
fn basis_points(whole: usize, part: usize) -> i64 {
    if whole == 0 {
        return 0;
    }
    let whole = i64::try_from(whole).unwrap_or(i64::MAX);
    let part = i64::try_from(part).unwrap_or(i64::MAX);
    (whole - part) * 10_000 / whole
}

/// Percentage with two decimals, from integer basis points.
fn percentage(bp: i64) -> String {
    let magnitude = bp.unsigned_abs();
    let sign = if bp < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", magnitude / 100, magnitude % 100)
}

/// Runs the Phase A gate on one corpus: probe reference selection, real v13
/// byte measurements for the keyed baseline and the implementable primed
/// candidate, whole-file totals, and the three gate verdicts.
pub fn gate_report(name: &str) -> Result<GateReport, Error> {
    let video = ssp_corpus(name)?;
    let ranges = ssp_corpus_shots(name);
    let control = name == CONTROL;
    let per_shot: Vec<Vec<Candidate>> = corpus_candidates(name)?;
    let limits = Limits::default();

    let mut rows = Vec::with_capacity(ranges.len());
    let mut independent_segments = 0usize;
    for (s, &range) in ranges.iter().enumerate() {
        let today = shot_today(&video, range, &limits)?;
        let intra = frame_intra(&video, range.0, &limits)?;
        independent_segments += today;
        let mut row = GateRow {
            shot: s,
            today,
            intra,
            primed_two_call: None,
            primed_impl: None,
            admitted: false,
            foundation: None,
            saving_bp: None,
        };
        if s > 0 {
            // Byte counts decide; distance only orders candidates on ties.
            let mut best: Option<(usize, &Candidate)> = None;
            for candidate in &per_shot[s] {
                let primed = primed_bytes(&video, candidate.frame, range, &limits)?;
                let better = match best {
                    None => true,
                    Some((bytes, current)) => match primed.cmp(&bytes) {
                        Ordering::Less => true,
                        Ordering::Greater => false,
                        // Byte ties fall back to the (deterministic)
                        // screening order: distance, then frame.
                        Ordering::Equal => {
                            candidate
                                .distance
                                .total_cmp(&current.distance)
                                .then(candidate.frame.cmp(&current.frame))
                                == Ordering::Less
                        }
                    },
                };
                if better {
                    best = Some((primed, candidate));
                }
            }
            if let Some((primed, candidate)) = best {
                row.primed_two_call = Some(primed);
                row.primed_impl = Some(primed);
                row.foundation = Some(candidate.frame);
                row.admitted = primed < today;
                if row.admitted {
                    row.saving_bp = Some(basis_points(today, primed));
                }
            }
        }
        rows.push(row);
    }

    let shots = ranges.len();
    let independent_total =
        V13_FRAMING + independent_segments + V13_INDEX_ENTRY * shots + V13_INDEX_TRAILER;
    let ssp_segments: usize = rows
        .iter()
        .map(|row| {
            if row.admitted {
                row.primed_impl.unwrap_or(row.today)
            } else {
                row.today
            }
        })
        .sum();
    let ssp_total = V14_HEADER + ssp_segments + V14_SHOT_INDEX_ENTRY * shots + V14_TRAILER;
    let saving_bp = basis_points(independent_total, ssp_total);
    let breadth_shots = rows
        .iter()
        .filter(|row| row.saving_bp.is_some_and(|bp| bp >= ENTRY_BP))
        .count();
    Ok(GateReport {
        corpus: name.to_owned(),
        control,
        rows,
        independent_total,
        ssp_total,
        saving_bp,
        gate_entry: !control && saving_bp >= ENTRY_BP,
        gate_control: saving_bp < CONTROL_BP,
        gate_breadth: breadth_shots >= BREADTH_ADMITTED,
        breadth_shots,
    })
}

/// The gate's TSV report: one header row, one row per shot, then the keyed
/// footer rows.
pub fn gate_tsv(report: &GateReport) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "corpus={}", report.corpus);
    let _ = writeln!(
        out,
        "shot\ttoday\tintra\tprimed_two_call\tprimed_impl\tadmitted\tfoundation"
    );
    for row in &report.rows {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.shot,
            row.today,
            row.intra,
            row.primed_two_call.map_or("-".into(), |v| v.to_string()),
            row.primed_impl.map_or("-".into(), |v| v.to_string()),
            usize::from(row.admitted),
            row.foundation.map_or("-".into(), |v| v.to_string()),
        );
    }
    let _ = writeln!(out, "independent_total={}", report.independent_total);
    let _ = writeln!(out, "ssp_total={}", report.ssp_total);
    let _ = writeln!(out, "saving_pct={}", percentage(report.saving_bp));
    let _ = writeln!(out, "gate_entry={}", pass_fail(report.gate_entry));
    let _ = writeln!(out, "gate_control={}", pass_fail(report.gate_control));
    let _ = writeln!(out, "gate_breadth={}", pass_fail(report.gate_breadth));
    let _ = writeln!(out, "gate_exact=PASS");
    let _ = writeln!(out, "gate={}", pass_fail(report.gate()));
    let _ = writeln!(
        out,
        "admitted={}",
        report.rows.iter().filter(|r| r.admitted).count()
    );
    out
}

fn pass_fail(passed: bool) -> &'static str {
    if passed {
        "PASS"
    } else {
        "FAIL"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate(video: &Video, frame: usize) -> Vec<Rgb> {
        video.frames[frame]
            [TICKER_ROWS * WIDTH as usize..(HEIGHT as usize - BANNER_ROWS) * WIDTH as usize]
            .to_vec()
    }

    fn bands(video: &Video, frame: usize) -> Vec<Rgb> {
        let total = WIDTH as usize * HEIGHT as usize;
        let mut out = Vec::with_capacity((TICKER_ROWS + BANNER_ROWS) * WIDTH as usize);
        out.extend_from_slice(&video.frames[frame][..TICKER_ROWS * WIDTH as usize]);
        out.extend_from_slice(
            &video.frames[frame][(HEIGHT as usize - BANNER_ROWS) * WIDTH as usize..total],
        );
        out
    }

    #[test]
    fn corpora_are_deterministic() {
        for name in CORPORA {
            let video = ssp_corpus(name).unwrap();
            assert_eq!(video, ssp_corpus(name).unwrap(), "{name}");
            assert!(ssp_corpus("no-such-corpus").is_err());
            assert!(ssp_corpus_shots("no-such-corpus").is_empty());
        }
    }

    #[test]
    fn every_frame_has_the_declared_extent() {
        for name in CORPORA {
            let video = ssp_corpus(name).unwrap();
            assert_eq!(video.width, WIDTH);
            assert_eq!(video.height, HEIGHT);
            assert_eq!(video.timebase_num, 1);
            assert_eq!(video.timebase_den, FPS);
            assert_eq!(video.frames.len(), SHOTS.len() * FRAMES_PER_SHOT);
            assert!(video
                .frames
                .iter()
                .all(|f| f.len() == WIDTH as usize * HEIGHT as usize));
            assert_eq!(ssp_corpus_shots(name), SHOTS);
        }
    }

    #[test]
    fn recurring_plates_are_bit_exact_and_other_elements_differ() {
        // Broadcast: the plate recurs bit-exactly (shots 0, 3, 6 checked,
        // and every pair), while bands never repeat between shots.
        let broadcast = ssp_corpus("ssp-broadcast").unwrap();
        for first in 0..SHOTS.len() {
            for second in first + 1..SHOTS.len() {
                let (a, b) = (first * FRAMES_PER_SHOT, second * FRAMES_PER_SHOT);
                assert_eq!(plate(&broadcast, a), plate(&broadcast, b));
                assert_ne!(bands(&broadcast, a), bands(&broadcast, b));
            }
        }
        // Slides: shots 0 and 5 are bit-exact whole frames; every chart shot
        // differs from them and animates between its own frames.
        let slides = ssp_corpus("ssp-slides").unwrap();
        assert_eq!(slides.frames[0], slides.frames[5 * FRAMES_PER_SHOT]);
        assert_eq!(
            slides.frames[0],
            slides.frames[5 * FRAMES_PER_SHOT + FRAMES_PER_SHOT - 1]
        );
        for shot in [1, 2, 3, 4, 6, 7] {
            let start = shot * FRAMES_PER_SHOT;
            assert_ne!(slides.frames[start], slides.frames[0]);
            assert_ne!(
                slides.frames[start],
                slides.frames[start + FRAMES_PER_SHOT - 1]
            );
        }
        // Mixed: the shared plate recurs across shots 0..3 and nowhere else.
        let mixed = ssp_corpus("ssp-mixed").unwrap();
        for second in 1..4 {
            assert_eq!(plate(&mixed, 0), plate(&mixed, second * FRAMES_PER_SHOT));
        }
        for second in 4..SHOTS.len() {
            assert_ne!(plate(&mixed, 0), plate(&mixed, second * FRAMES_PER_SHOT));
        }
    }

    #[test]
    fn negative_control_has_no_exact_recurrence() {
        let control = ssp_corpus("ssp-independent").unwrap();
        for first in 0..SHOTS.len() {
            for second in first + 1..SHOTS.len() {
                let (a, b) = (first * FRAMES_PER_SHOT, second * FRAMES_PER_SHOT);
                assert_ne!(control.frames[a], control.frames[b]);
            }
        }
    }

    #[test]
    fn the_real_detector_finds_the_scripted_cuts() {
        for name in CORPORA {
            let video = ssp_corpus(name).unwrap();
            let byte_frames: Vec<Vec<u8>> = video
                .frames
                .iter()
                .map(|frame| frame.iter().flatten().copied().collect())
                .collect();
            let refs: Vec<&[u8]> = byte_frames.iter().map(Vec::as_slice).collect();
            let mut diffs = vec![0.0; refs.len()];
            for t in 1..refs.len() {
                diffs[t] = mad(refs[t - 1], refs[t]);
            }
            let cuts = detect_cuts(&diffs, CUT_ABSOLUTE, CUT_RATIO, CUT_WINDOW, MIN_SHOT);
            assert_eq!(
                probe_shots(&cuts, video.frames.len()),
                ssp_corpus_shots(name),
                "{name}"
            );
        }
    }
}
