//! VVF-PDR statistical-continuity probe: how much of the model-restart cost
//! of cutting samples bricks shorter can starting statistics recover?
//!
//! Usage: cargo run --release -p vvf-verify --example seed_probe -- IN.vvf FRAMES [--workers N]
//!
//! For every samples brick of IN, the brick is decoded and cut into runs of
//! FRAMES frames. Cut 0 starts where the original brick did, so only cuts
//! 1.. carry a restart penalty; they are encoded (sizes only, nothing is
//! written) as:
//!   fresh       samples mode as today: trained geometric colour priors
//!               (the v13 presets, TD-004 Phase 3b), everything else fresh;
//!   inherit     colour trees start from the residual histogram of the
//!               brick's earlier cuts, blended with the presets (an upper
//!               bound for carrying colour statistics forward: free to
//!               store, but cut k then depends on cuts 0..k-1);
//!   seed-inh    one geometric ratio per colour context fitted to the
//!               earlier cuts (96 numbers, the preset's own form; same
//!               dependency, nothing stored);
//!   seed-self   the same 96 ratios fitted to the cut's own residuals and
//!               charged 192 bytes per cut (keeps each cut independent).
//! Only colour trees are seeded: bias correction, predictor-selection
//! counters and structure trees still start fresh, so the gap to `fresh`
//! is what colour statistics alone can recover. The seeded sizes are
//! encoder-side bounds: no decoder reads seeds yet.
use std::fs::File;
use std::io::BufReader;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use vvf_container::coded::{
    coded_mode, collect_residuals, colour_priors, decode_samples_range, encode_samples,
    set_prior_params, set_prior_table, take_residuals,
};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb, Video};

const CONTEXTS: usize = 2 * 3 * 16;
const SEED_BYTES: u64 = 2 * CONTEXTS as u64;
/// Pseudo-count of the preset in the inherited trees.
const PRESET_WEIGHT: f64 = 64.0;

/// Leaf distribution of one 8-bit tree from its node probabilities (heap
/// layout, node n's probability of a 0 bit in 1/2^15).
fn leaves(nodes: &[u16]) -> Vec<f64> {
    (0..256usize)
        .map(|v| {
            let mut p = 1.0;
            let mut node = 1usize;
            for bit in (0..8).rev() {
                let zero = f64::from(nodes[node]) / 32768.0;
                let b = (v >> bit) & 1;
                p *= if b == 0 { zero } else { 1.0 - zero };
                node = 2 * node + b;
            }
            p
        })
        .collect()
}

/// Node probabilities of a tree whose leaves weigh `w`.
fn nodes(w: &[f64]) -> Vec<u16> {
    let mut sums = vec![0.0f64; 512];
    sums[256..512].copy_from_slice(w);
    for n in (1..256).rev() {
        sums[n] = sums[2 * n] + sums[2 * n + 1];
    }
    let mut out = vec![16384u16; 256];
    for n in 1..256 {
        let p = (sums[2 * n] / sums[n] * 32768.0).round();
        out[n] = p.clamp(32.0, 32768.0 - 32.0) as u16;
    }
    out
}

/// The two-sided geometric leaf distribution of ratio `r`/2^16.
fn geometric(r: u16) -> Vec<f64> {
    let q = f64::from(r) / 65536.0;
    let w: Vec<f64> = (0..256usize)
        .map(|v| q.powi(v.min(256 - v) as i32))
        .collect();
    let total: f64 = w.iter().sum();
    w.into_iter().map(|x| x / total).collect()
}

/// The ratio (on a grid) minimising the cross-entropy of `weights`.
fn fit(weights: &[f64], grid: &[(u16, Vec<f64>)]) -> u16 {
    grid.iter()
        .map(|(r, pmf)| {
            let bits: f64 = weights
                .iter()
                .zip(pmf)
                .filter(|(w, _)| **w > 0.0)
                .map(|(w, p)| -w * p.max(1e-12).log2())
                .sum();
            (bits, *r)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(0, |x| x.1)
}

struct Model {
    preset: Vec<Vec<f64>>,
    preset_ratio: Vec<u16>,
    grid: Vec<(u16, Vec<f64>)>,
}

impl Model {
    fn new() -> Self {
        let table = colour_priors(2);
        let preset: Vec<Vec<f64>> = (0..CONTEXTS)
            .map(|c| leaves(&table[c << 8..(c + 1) << 8]))
            .collect();
        let grid: Vec<(u16, Vec<f64>)> = (1..=255u32)
            .map(|i| {
                let r =
                    (65536.0 * (1.0 - (1.0 - f64::from(i) / 256.0).powi(3))).min(65535.0) as u16;
                (r.max(1), geometric(r.max(1)))
            })
            .collect();
        let preset_ratio = preset.iter().map(|pmf| fit(pmf, &grid)).collect();
        Self {
            preset,
            preset_ratio,
            grid,
        }
    }

    fn table(&self, hist: &[u64]) -> Vec<u16> {
        let mut out = vec![16384u16; CONTEXTS << 8];
        for c in 0..CONTEXTS {
            let w: Vec<f64> = (0..256)
                .map(|v| hist[(c << 8) + v] as f64 + PRESET_WEIGHT * self.preset[c][v])
                .collect();
            out[c << 8..(c + 1) << 8].copy_from_slice(&nodes(&w));
        }
        out
    }

    fn seeds(&self, hist: &[u64]) -> Vec<u16> {
        (0..CONTEXTS)
            .map(|c| {
                let w: Vec<f64> = (0..256).map(|v| hist[(c << 8) + v] as f64).collect();
                if w.iter().sum::<f64>() < 1.0 {
                    self.preset_ratio[c]
                } else {
                    fit(&w, &self.grid)
                }
            })
            .collect()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let frames: u32 = args[2].parse().expect("FRAMES");
    let workers: usize = args
        .iter()
        .position(|a| a == "--workers")
        .and_then(|i| args.get(i + 1))
        .map_or(8, |n| n.parse().expect("--workers N"));
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file =
        TiledFile::open(BufReader::new(File::open(path).expect("open")), &limits).expect("tiled");
    let plan = file.plan();
    let index = file.index().clone();
    let samples: Vec<(usize, Vec<u8>)> = (0..plan.brick_count())
        .map(|b| (b, file.brick_bytes(b, &limits).expect("brick")))
        .filter(|(_, bytes)| matches!(coded_mode(bytes), Some("samples" | "keyed-samples")))
        .collect();
    let model = Model::new();
    let next = AtomicUsize::new(0);
    // fresh, inherit, seed-inh, seed-self (bytes of cuts 1..), cuts
    let totals = Mutex::new([0u64; 7]);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((brick, bytes)) = samples.get(i) else {
                    break;
                };
                let (tile, window) = plan.brick(*brick);
                let rect = plan.tile(tile);
                let (start, end) = plan.window(window);
                let mut all: Vec<Vec<Rgb>> = Vec::new();
                decode_samples_range(bytes, 0, end - start, &limits, |_, f| {
                    all.push(f.to_vec());
                    Ok(())
                })
                .expect("decode");
                let video = |frames: &[Vec<Rgb>]| Video {
                    width: rect.width,
                    height: rect.height,
                    timebase_num: index.timebase_num,
                    timebase_den: index.timebase_den,
                    frames: frames.to_vec(),
                };
                let mut earlier = vec![0u64; CONTEXTS << 8];
                let mut sums = [0u64; 7];
                for (k, cut) in all.chunks(frames as usize).enumerate() {
                    let v = video(cut);
                    collect_residuals(true);
                    let fresh = encode_samples(&v, &limits).expect("fresh").len() as u64;
                    let own = take_residuals();
                    collect_residuals(false);
                    if k > 0 {
                        set_prior_table(Some(model.table(&earlier)));
                        let inherit = encode_samples(&v, &limits).expect("inherit").len() as u64;
                        set_prior_table(None);
                        set_prior_params(Some(model.seeds(&earlier)));
                        let seed_inh = encode_samples(&v, &limits).expect("seed").len() as u64;
                        set_prior_params(Some(model.seeds(&own)));
                        let seed_self = encode_samples(&v, &limits).expect("seed").len() as u64;
                        set_prior_params(None);
                        // Controls: the presets' own tree, and their fitted
                        // ratios, must reproduce `fresh` (or come close).
                        set_prior_table(Some(colour_priors(2)));
                        let control_table =
                            encode_samples(&v, &limits).expect("control").len() as u64;
                        set_prior_table(None);
                        set_prior_params(Some(model.preset_ratio.clone()));
                        let control_ratio =
                            encode_samples(&v, &limits).expect("control").len() as u64;
                        set_prior_params(None);
                        sums[5] += control_table;
                        sums[6] += control_ratio;
                        sums[0] += fresh;
                        sums[1] += inherit;
                        sums[2] += seed_inh;
                        sums[3] += seed_self + SEED_BYTES;
                        sums[4] += 1;
                    }
                    for (a, b) in earlier.iter_mut().zip(&own) {
                        *a += b;
                    }
                }
                let mut t = totals.lock().expect("totals");
                for (a, b) in t.iter_mut().zip(sums) {
                    *a += b;
                }
            });
        }
    });
    let t = totals.into_inner().expect("totals");
    let mb = |x: i64| format!("{:+.3} MB", x as f64 / 1e6);
    println!(
        "file={path} samples_bricks={} cut_frames={frames} cuts_after_first={}",
        samples.len(),
        t[4]
    );
    println!("cuts 1.. fresh bytes {:.3} MB", t[0] as f64 / 1e6);
    for (name, i) in [
        ("control: preset tree", 5),
        ("control: preset ratios refitted", 6),
        ("inherit (tree, dependent)", 1),
        ("seed-inh (96 ratios, dependent)", 2),
        ("seed-self (96 ratios + 192 B, independent)", 3),
    ] {
        println!(
            "  {name:44} {} vs fresh ({:+.2}%)",
            mb(t[i] as i64 - t[0] as i64),
            100.0 * (t[i] as f64 / t[0] as f64 - 1.0)
        );
    }
}
