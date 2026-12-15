//! Differential correctness: VVF decoder (A) = WEFT-REF (B) = WEFT-CPU (C),
//! for every pass and every single-pass ablation, on generated programmes.

use proptest::prelude::*;
use vvf_core::{Gate, GateKind, Programme as VvfProgramme, Rgb};
use vvf_weft::passes::{self, PassSet};
use vvf_weft::{cpu, lift, reference, text, Limits};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A valid VVF programme. A small palette makes equal neighbours (and so
/// mergeable RWUs) common; `shared` makes whole rows share one schedule.
fn generate(seed: u64) -> VvfProgramme {
    let mut rng = Rng(seed | 1);
    let width = 1 + rng.below(12) as u32;
    let height = 1 + rng.below(6) as u32;
    let frames = 1 + rng.below(24) as u32;
    let palette: Vec<Rgb> = (0..1 + rng.below(6))
        .map(|_| [rng.next() as u8, rng.next() as u8, rng.next() as u8])
        .collect();
    let shared = rng.below(3) == 0;
    let colour = |rng: &mut Rng| -> Rgb {
        if rng.below(4) == 0 {
            [rng.next() as u8, rng.next() as u8, rng.next() as u8]
        } else {
            palette[rng.below(palette.len() as u64) as usize]
        }
    };
    let cuts_for = |rng: &mut Rng| -> Vec<u32> {
        let mut cuts = vec![0];
        let mut t = 0;
        while t < frames {
            t = (t + 1 + rng.below(frames as u64) as u32).min(frames);
            cuts.push(t);
        }
        cuts
    };
    let shared_cuts = cuts_for(&mut rng);
    let mut pixels = Vec::new();
    for _ in 0..width * height {
        let cuts = if shared {
            shared_cuts.clone()
        } else {
            cuts_for(&mut rng)
        };
        let mut schedule = Vec::new();
        for w in cuts.windows(2) {
            let (start, end) = (w[0], w[1]);
            let len = end - start;
            let reference = colour(&mut rng);
            let kind = match rng.below(if len >= 2 { 4 } else { 1 }) {
                0 => GateKind::Constant,
                1 => GateKind::Linear {
                    end: colour(&mut rng),
                },
                2 => {
                    let mut ticks = vec![0];
                    for o in 1..len - 1 {
                        if rng.below(3) == 0 {
                            ticks.push(o);
                        }
                    }
                    ticks.push(len - 1);
                    let knots = ticks
                        .iter()
                        .enumerate()
                        .map(|(i, &o)| (o, if i == 0 { reference } else { colour(&mut rng) }))
                        .collect();
                    GateKind::PiecewiseLinear { knots }
                }
                _ => {
                    let mut samples = vec![reference];
                    samples.extend((1..len).map(|_| colour(&mut rng)));
                    GateKind::Raw { samples }
                }
            };
            schedule.push(Gate {
                start,
                end,
                reference,
                kind,
            });
        }
        pixels.push(schedule);
    }
    VvfProgramme {
        width,
        height,
        timebase_num: 1,
        timebase_den: 30,
        frame_count: frames,
        pixels,
    }
}

const MAX: usize = 1 << 30;

/// Path A: VVF's per-pixel decoder, as it was before WEFT (carry off).
fn path_a(p: &VvfProgramme, start: u32, end: u32) -> Vec<Vec<Rgb>> {
    vvf_decoder::Decoder::new(p.clone(), vvf_core::Limits::default())
        .unwrap()
        .with_carry(false)
        .decode_sequence(start, end)
        .unwrap()
        .frames
}

/// Path D: VVF's default decoder, frame carry streamed as the tiled decoder
/// runs every programme brick (VVF-WEFT-001, gate G14's D2, ported).
fn path_d(p: &VvfProgramme, start: u32, end: u32) -> Vec<Vec<Rgb>> {
    let mut frames = Vec::new();
    vvf_decoder::Decoder::new(p.clone(), vvf_core::Limits::default())
        .unwrap()
        .stream_sequence(start, end, |_, frame| {
            frames.push(frame.to_vec());
            Ok(())
        })
        .unwrap();
    frames
}

fn ablations() -> Vec<PassSet> {
    let mut sets = vec![PassSet::NONE, PassSet::ALL];
    for name in PassSet::NAMES {
        sets.push(PassSet::without(name).unwrap());
        let mut only = PassSet::NONE;
        match name {
            "canonicalise" => only.canonicalise = true,
            "split-piecewise" => only.split_piecewise = true,
            "merge-spans" => only.merge_spans = true,
            "merge-rows" => only.merge_rows = true,
            _ => only.merge_rects = true,
        }
        sets.push(only);
    }
    sets
}

fn check(seed: u64) {
    let p = generate(seed);
    let limits = Limits::default();
    let frames = p.frame_count;
    let a = path_a(&p, 0, frames);
    let lifted = lift::lift_programme(&p, &vvf_core::Limits::default(), &limits).unwrap();
    let (b, ref_stats) = reference::execute(&lifted, 0, frames, MAX).unwrap();
    assert_eq!(a, b, "seed {seed}: WEFT-REF differs from VVF");
    assert_eq!(
        ref_stats.evaluations,
        u64::from(p.width * p.height * frames)
    );
    // WEFT-S round trip.
    let reparsed = text::parse(&text::print(lifted.programme()), &limits).unwrap();
    assert_eq!(
        reparsed.programme(),
        lifted.programme(),
        "seed {seed}: WEFT-S round trip"
    );
    // Path D: VVF's default frame-carry path, checked against WEFT-REF as
    // well as path A, over the whole programme and a random window.
    assert_eq!(
        path_d(&p, 0, frames),
        b,
        "seed {seed}: path D differs from WEFT-REF"
    );
    {
        let mut rng = Rng(seed ^ 0x2545_f491);
        let s = rng.below(frames as u64) as u32;
        let e = s + 1 + rng.below((frames - s) as u64) as u32;
        assert_eq!(
            path_a(&p, s, e),
            path_d(&p, s, e),
            "seed {seed}: path D random access"
        );
        assert_eq!(
            reference::execute(&lifted, s, e, MAX).unwrap().0,
            path_d(&p, s, e),
            "seed {seed}: path D random access against WEFT-REF"
        );
    }
    // Fused route.
    let plan = vvf_weft::direct::compile(p.clone(), &vvf_core::Limits::default()).unwrap();
    let (c, _) = cpu::execute(&plan, 0, frames, MAX).unwrap();
    assert_eq!(a, c, "seed {seed}: fused route differs from VVF");
    let mut rng = Rng(seed ^ 0x5bd1_e995);
    let s = rng.below(frames as u64) as u32;
    let e = s + 1 + rng.below((frames - s) as u64) as u32;
    assert_eq!(
        path_a(&p, s, e),
        cpu::execute(&plan, s, e, MAX).unwrap().0,
        "seed {seed}: fused random access"
    );
    for set in ablations() {
        let (optimised, _) = passes::run(lifted.clone(), set, &limits).unwrap();
        let (b2, _) = reference::execute(&optimised, 0, frames, MAX).unwrap();
        assert_eq!(a, b2, "seed {seed}: passes {set:?} changed WEFT-REF output");
        let reparsed = text::parse(&text::print(optimised.programme()), &limits).unwrap();
        assert_eq!(reparsed.programme(), optimised.programme());
        let plan = cpu::lower(optimised);
        let (c, stats) = cpu::execute(&plan, 0, frames, MAX).unwrap();
        assert_eq!(a, c, "seed {seed}: WEFT-CPU differs from VVF with {set:?}");
        assert_eq!(stats.carries, u64::from(frames - 1));
        // Random access: any sub-interval, starting mid-span.
        let mut rng = Rng(seed ^ 0x9e37_79b9);
        let s = rng.below(frames as u64) as u32;
        let e = s + 1 + rng.below((frames - s) as u64) as u32;
        let (c, _) = cpu::execute(&plan, s, e, MAX).unwrap();
        assert_eq!(
            path_a(&p, s, e),
            c,
            "seed {seed}: random access [{s},{e}) with {set:?}"
        );
    }
}

#[test]
fn fixed_seeds() {
    for seed in 1..200 {
        check(seed);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]
    #[test]
    fn generated_programmes_agree(seed in any::<u64>()) {
        check(seed);
    }

    #[test]
    fn interpolation_matches_vvf(a in any::<[u8; 3]>(), b in any::<[u8; 3]>(), span in 1u32..2000, frac in 0u32..=1000) {
        let offset = (u64::from(span) * u64::from(frac) / 1000) as u32;
        prop_assert_eq!(vvf_weft::ir::interpolate(a, b, offset, span), vvf_core::interpolate_rgb(a, b, offset, span));
    }

    /// The incremental ramp lanes equal direct interpolation at every offset.
    #[test]
    fn incremental_ramp_is_exact(a in any::<[u8; 3]>(), b in any::<[u8; 3]>(), den in 1u32..600, start in 0u32..600) {
        let len = den + 1;
        let start = start % len;
        let src = format!("weft 0.1\ndomain 2 1 {len}\nramp 0 0 2 1 0 {len} {den} p {} {} {} 0 0 0 p {} {} {} 255 255 255\n",
            a[0], a[1], a[2], b[0], b[1], b[2]);
        let valid = text::parse(&src, &Limits::default()).unwrap();
        let plan = cpu::lower(valid);
        let (frames, _) = cpu::execute(&plan, start, len, MAX).unwrap();
        for (i, f) in frames.iter().enumerate() {
            let o = start + i as u32;
            prop_assert_eq!(f[0], vvf_weft::ir::interpolate(a, b, o, den));
            prop_assert_eq!(f[1], vvf_weft::ir::interpolate([0, 0, 0], [255, 255, 255], o, den));
        }
    }
}
