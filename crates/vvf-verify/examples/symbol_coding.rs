//! Multi-symbol coding experiment: how much faster could samples-mode
//! colour residuals decode with fewer sequential coding steps per pixel,
//! and at what size?
//!
//! Usage:
//!   taskset -c CPU cargo run --release -p vvf-verify --example symbol_coding -- \
//!       FILE.vvf [--bricks N] [--rounds R]
//!
//! For up to N samples bricks of FILE (spread evenly), the brick is decoded
//! and encoded again with the residual trace on, which records each coded
//! colour residual (0..=255, after prediction) with its tree context (set,
//! channel, activity bucket: 96 contexts). Only that colour stream is
//! recoded below; predictions, bias correction and predictor selection are
//! unchanged and their cost is not part of these timings. Every variant
//! is decoded and checked symbol for symbol; decode time is the best of R
//! rounds, contexts supplied from memory as a real decoder would have them.
//!
//!   V0 binary   today's scheme re-implemented: 8 adaptive binary decisions
//!               per channel (LZMA-style range coder, 15-bit probabilities,
//!               shift 5, trees initialised from the v13 colour presets);
//!   V1 zflag    one adaptive "all three residuals are 0" flag per pixel
//!               (context: the first channel's tree, previous pixel's flag),
//!               then V0 trees only for the other pixels;
//!   V2 nibble   two adaptive 16-ary symbols per channel (high nibble by
//!               context, low nibble by context and high nibble), one
//!               division per symbol, frequencies seeded from the presets;
//!   V3 rans     static rANS, one 8-bit symbol per step by table lookup,
//!               per-brick tables (12-bit) charged at 8 + 12 bits per
//!               distinct symbol plus 9 bits per context;
//!   V4 zf+rans  V1's flag (binary coder) + V3 for the non-zero pixels.
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::{
    coded_mode, colour_priors, decode_samples_range, encode_samples, take_residual_trace,
    trace_residuals,
};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb, Video};

const CTX: usize = 96;
const PBITS: u32 = 15;
const ONE: u16 = 1 << PBITS;
const SHIFT: u32 = 5;
const TOP: u32 = 1 << 24;

// ---------- binary range coder (as vvf's) ----------
struct BinEnc {
    low: u64,
    range: u32,
    cache: u8,
    pending: u64,
    out: Vec<u8>,
}
impl BinEnc {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }
    #[inline]
    fn bit(&mut self, p: &mut u16, bit: bool) {
        let bound = (self.range >> PBITS) * u32::from(*p);
        if bit {
            self.low += u64::from(bound);
            self.range -= bound;
            *p -= *p >> SHIFT;
        } else {
            self.range = bound;
            *p += (ONE - *p) >> SHIFT;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift_low();
        }
    }
    fn shift_low(&mut self) {
        if (self.low as u32) < 0xFF00_0000 || (self.low >> 32) != 0 {
            let carry = (self.low >> 32) as u8;
            let mut byte = self.cache;
            loop {
                self.out.push(byte.wrapping_add(carry));
                byte = 0xFF;
                self.pending -= 1;
                if self.pending == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
        }
        self.pending += 1;
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}
struct BinDec<'a> {
    code: u32,
    range: u32,
    input: &'a [u8],
    at: usize,
}
impl<'a> BinDec<'a> {
    fn new(input: &'a [u8]) -> Self {
        let mut d = Self {
            code: 0,
            range: u32::MAX,
            input,
            at: 1,
        };
        for _ in 0..4 {
            d.code = (d.code << 8) | u32::from(d.next());
        }
        d
    }
    #[inline]
    fn next(&mut self) -> u8 {
        let b = self.input.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }
    #[inline]
    fn bit(&mut self, p: &mut u16) -> bool {
        let bound = (self.range >> PBITS) * u32::from(*p);
        let bit = if self.code < bound {
            self.range = bound;
            *p += (ONE - *p) >> SHIFT;
            false
        } else {
            self.code -= bound;
            self.range -= bound;
            *p -= *p >> SHIFT;
            true
        };
        while self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.next());
        }
        bit
    }
}

fn tree_enc(e: &mut BinEnc, probs: &mut [u16], ctx: usize, sym: u8) {
    let mut node = 1usize;
    for shift in (0..8).rev() {
        let b = (sym >> shift) & 1 == 1;
        e.bit(&mut probs[(ctx << 8) + node], b);
        node = 2 * node + usize::from(b);
    }
}
#[inline]
fn tree_dec(d: &mut BinDec, probs: &mut [u16], ctx: usize) -> u8 {
    let mut node = 1usize;
    for _ in 0..8 {
        node = 2 * node + usize::from(d.bit(&mut probs[(ctx << 8) + node]));
    }
    (node - 256) as u8
}

// ---------- multi-symbol range coder (16-ary adaptive) ----------
const FTOP: u32 = 1 << 16;
#[derive(Clone)]
struct Freq {
    f: [u32; 16],
    total: u32,
}
impl Freq {
    fn from_weights(w: &[f64; 16]) -> Self {
        let sum: f64 = w.iter().sum();
        let mut f = [1u32; 16];
        for i in 0..16 {
            f[i] = 1 + (w[i] / sum * 1024.0) as u32;
        }
        Self {
            f,
            total: f.iter().sum(),
        }
    }
    #[inline]
    fn update(&mut self, s: usize) {
        self.f[s] += 24;
        self.total += 24;
        if self.total > FTOP {
            self.total = 0;
            for v in &mut self.f {
                *v = v.div_ceil(2);
                self.total += *v;
            }
        }
    }
}
struct MsEnc {
    inner: BinEnc,
}
impl MsEnc {
    fn put(&mut self, m: &mut Freq, s: usize) {
        let cum: u32 = m.f[..s].iter().sum();
        let e = &mut self.inner;
        let r = e.range / m.total;
        e.low += u64::from(r * cum);
        e.range = r * m.f[s];
        while e.range < TOP {
            e.range <<= 8;
            e.shift_low();
        }
        m.update(s);
    }
}
struct MsDec<'a> {
    inner: BinDec<'a>,
}
impl MsDec<'_> {
    #[inline]
    fn get(&mut self, m: &mut Freq) -> usize {
        let d = &mut self.inner;
        let r = d.range / m.total;
        let v = (d.code / r).min(m.total - 1);
        let mut s = 0usize;
        let mut cum = 0u32;
        while cum + m.f[s] <= v {
            cum += m.f[s];
            s += 1;
        }
        d.code -= r * cum;
        d.range = r * m.f[s];
        while d.range < TOP {
            d.range <<= 8;
            d.code = (d.code << 8) | u32::from(d.next());
        }
        m.update(s);
        s
    }
}

// ---------- static rANS ----------
const MBITS: u32 = 12;
const M: u32 = 1 << MBITS;
const L: u32 = 1 << 23;
struct Tables {
    freq: Vec<[u16; 256]>,
    cum: Vec<[u16; 257]>,
    slot: Vec<u8>,
    table_bits: u64,
}
fn tables(ctxs: &[u8], syms: &[u8]) -> Tables {
    let mut counts = vec![[0u64; 256]; CTX];
    for (&c, &s) in ctxs.iter().zip(syms) {
        counts[c as usize][s as usize] += 1;
    }
    let mut freq = vec![[0u16; 256]; CTX];
    let mut cum = vec![[0u16; 257]; CTX];
    let mut slot = vec![0u8; CTX * M as usize];
    let mut table_bits = 0u64;
    for c in 0..CTX {
        let total: u64 = counts[c].iter().sum();
        if total == 0 {
            continue;
        }
        let distinct = counts[c].iter().filter(|&&n| n > 0).count() as u64;
        table_bits += 9 + distinct * (8 + MBITS as u64);
        let mut f = [0u32; 256];
        for s in 0..256 {
            if counts[c][s] > 0 {
                f[s] = ((counts[c][s] * u64::from(M)) / total).max(1) as u32;
            }
        }
        let sum: u32 = f.iter().sum();
        let big = (0..256).max_by_key(|&s| f[s]).unwrap_or(0);
        f[big] = (f[big] as i64 + i64::from(M) - i64::from(sum)) as u32;
        let mut acc = 0u32;
        for s in 0..256 {
            freq[c][s] = f[s] as u16;
            cum[c][s] = acc as u16;
            for k in acc..acc + f[s] {
                slot[c * M as usize + k as usize] = s as u8;
            }
            acc += f[s];
        }
        cum[c][256] = acc as u16;
    }
    Tables {
        freq,
        cum,
        slot,
        table_bits,
    }
}
fn rans_enc(t: &Tables, ctxs: &[u8], syms: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut x: u32 = L;
    for i in (0..syms.len()).rev() {
        let (c, s) = (ctxs[i] as usize, syms[i] as usize);
        let f = u32::from(t.freq[c][s]);
        let x_max = ((L >> MBITS) << 8) * f;
        while x >= x_max {
            out.push(x as u8);
            x >>= 8;
        }
        x = ((x / f) << MBITS) + (x % f) + u32::from(t.cum[c][s]);
    }
    out.extend_from_slice(&x.to_le_bytes());
    out.reverse();
    out
}
struct RansDec<'a> {
    x: u32,
    input: &'a [u8],
    at: usize,
}
impl<'a> RansDec<'a> {
    fn new(input: &'a [u8]) -> Self {
        let x = u32::from_be_bytes([input[0], input[1], input[2], input[3]]);
        Self { x, input, at: 4 }
    }
    #[inline]
    fn get(&mut self, t: &Tables, c: usize) -> u8 {
        let slot = self.x & (M - 1);
        let s = t.slot[c * M as usize + slot as usize];
        let f = u32::from(t.freq[c][s as usize]);
        self.x = f * (self.x >> MBITS) + slot - u32::from(t.cum[c][s as usize]);
        while self.x < L {
            self.x = (self.x << 8) | u32::from(self.input.get(self.at).copied().unwrap_or(0));
            self.at += 1;
        }
        s
    }
}

// ---------- experiment ----------
fn best<T>(rounds: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::MAX;
    let mut out = None;
    for _ in 0..rounds {
        let t = Instant::now();
        let v = f();
        best = best.min(t.elapsed().as_secs_f64());
        out = Some(v);
    }
    (best, out.expect("a round"))
}

#[derive(Default, Clone, Copy)]
struct Row {
    bytes: u64,
    secs: f64,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let opt = |name: &str, default: usize| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map_or(default, |v| v.parse().expect("number"))
    };
    let (max_bricks, rounds) = (opt("--bricks", 12), opt("--rounds", 3));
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
    let samples: Vec<usize> = (0..plan.brick_count())
        .filter(|&b| {
            let bytes = file.brick_bytes(b, &limits).expect("brick");
            matches!(coded_mode(&bytes), Some("samples" | "keyed-samples"))
        })
        .collect();
    let step = (samples.len() / max_bricks.max(1)).max(1);
    let chosen: Vec<usize> = samples
        .iter()
        .copied()
        .step_by(step)
        .take(max_bricks)
        .collect();
    // Presets: leaf weights per context, for nibble seeding.
    let presets = colour_priors(2);
    let leaf = |c: usize| -> Vec<f64> {
        (0..256usize)
            .map(|v| {
                let (mut p, mut node) = (1.0, 1usize);
                for bit in (0..8).rev() {
                    let zero = f64::from(presets[(c << 8) + node]) / 32768.0;
                    let b = (v >> bit) & 1;
                    p *= if b == 0 { zero } else { 1.0 - zero };
                    node = 2 * node + b;
                }
                p
            })
            .collect()
    };
    let leaves: Vec<Vec<f64>> = (0..CTX).map(leaf).collect();
    let mut hi_seed = Vec::new();
    let mut lo_seed = Vec::new();
    for leaf in &leaves {
        let mut h = [0f64; 16];
        for v in 0..256 {
            h[v >> 4] += leaf[v];
        }
        hi_seed.push(Freq::from_weights(&h));
        for hn in 0..16 {
            let mut l = [0f64; 16];
            for ln in 0..16 {
                l[ln] = leaf[(hn << 4) | ln];
            }
            lo_seed.push(Freq::from_weights(&l));
        }
    }
    let names = [
        "V0 binary",
        "V1 zflag",
        "V2 nibble",
        "V3 rans",
        "V4 zf+rans",
    ];
    let steps_name = ["24/px", "1+24·nz", "6/px", "3/px", "1+3·nz"];
    let mut rows = [Row::default(); 5];
    let (mut pixels, mut nonzero, mut stored, mut symbols_total) = (0u64, 0u64, 0u64, 0u64);
    let mut full_secs = 0f64;
    for &brick in &chosen {
        let bytes = file.brick_bytes(brick, &limits).expect("brick");
        stored += bytes.len() as u64;
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        // The real decoder on the stored brick, timed whole (prediction,
        // bias, selection and colour decoding), frames kept for the trace.
        let (secs, frames) = best(rounds, || {
            let mut frames: Vec<Vec<Rgb>> = Vec::new();
            decode_samples_range(&bytes, 0, end - start, &limits, |_, f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .expect("decode");
            frames
        });
        full_secs += secs;
        let video = Video {
            width: rect.width,
            height: rect.height,
            timebase_num: index.timebase_num,
            timebase_den: index.timebase_den,
            frames,
        };
        trace_residuals(true);
        encode_samples(&video, &limits).expect("encode");
        let trace = take_residual_trace();
        trace_residuals(false);
        let px = rect.pixels() as u64 * u64::from(end - start);
        assert_eq!(trace.len() as u64, 3 * px, "three coded channels per pixel");
        let ctxs: Vec<u8> = trace.iter().map(|t| (t >> 8) as u8).collect();
        let syms: Vec<u8> = trace.iter().map(|t| (t & 255) as u8).collect();
        let n = syms.len();
        pixels += px;
        symbols_total += n as u64;
        // Zero flags and the non-zero pixels' symbols.
        let flags: Vec<bool> = syms.chunks_exact(3).map(|p| p == [0, 0, 0]).collect();
        nonzero += flags.iter().filter(|z| !**z).count() as u64;
        let (mut nz_ctx, mut nz_sym) = (Vec::new(), Vec::new());
        for (i, z) in flags.iter().enumerate() {
            if !z {
                nz_ctx.extend_from_slice(&ctxs[3 * i..3 * i + 3]);
                nz_sym.extend_from_slice(&syms[3 * i..3 * i + 3]);
            }
        }
        let mut out = vec![0u8; n];
        let check = |out: &[u8], name: &str| assert_eq!(out, &syms[..], "{name} round trip");
        // V0
        let mut probs = presets.clone();
        let mut e = BinEnc::new();
        for i in 0..n {
            tree_enc(&mut e, &mut probs, ctxs[i] as usize, syms[i]);
        }
        let v0 = e.finish();
        let (secs, _) = best(rounds, || {
            let mut probs = presets.clone();
            let mut d = BinDec::new(&v0);
            for i in 0..n {
                out[i] = tree_dec(&mut d, &mut probs, ctxs[i] as usize);
            }
        });
        check(&out, "V0");
        rows[0].bytes += v0.len() as u64;
        rows[0].secs += secs;
        // V1
        let mut probs = presets.clone();
        let mut fp = vec![ONE / 2; CTX * 2];
        let mut e = BinEnc::new();
        let mut prev = 1usize;
        for (p, z) in flags.iter().enumerate() {
            e.bit(&mut fp[ctxs[3 * p] as usize * 2 + prev], *z);
            prev = usize::from(*z);
            if !z {
                for i in 3 * p..3 * p + 3 {
                    tree_enc(&mut e, &mut probs, ctxs[i] as usize, syms[i]);
                }
            }
        }
        let v1 = e.finish();
        let (secs, _) = best(rounds, || {
            let mut probs = presets.clone();
            let mut fp = vec![ONE / 2; CTX * 2];
            let mut d = BinDec::new(&v1);
            let mut prev = 1usize;
            for p in 0..n / 3 {
                let z = d.bit(&mut fp[ctxs[3 * p] as usize * 2 + prev]);
                prev = usize::from(z);
                for i in 3 * p..3 * p + 3 {
                    out[i] = if z {
                        0
                    } else {
                        tree_dec(&mut d, &mut probs, ctxs[i] as usize)
                    };
                }
            }
        });
        check(&out, "V1");
        rows[1].bytes += v1.len() as u64;
        rows[1].secs += secs;
        // V2
        let (mut hi, mut lo) = (hi_seed.clone(), lo_seed.clone());
        let mut e = MsEnc {
            inner: BinEnc::new(),
        };
        for i in 0..n {
            let (c, s) = (ctxs[i] as usize, syms[i] as usize);
            e.put(&mut hi[c], s >> 4);
            e.put(&mut lo[c * 16 + (s >> 4)], s & 15);
        }
        let v2 = e.inner.finish();
        let (secs, _) = best(rounds, || {
            let (mut hi, mut lo) = (hi_seed.clone(), lo_seed.clone());
            let mut d = MsDec {
                inner: BinDec::new(&v2),
            };
            for i in 0..n {
                let c = ctxs[i] as usize;
                let h = d.get(&mut hi[c]);
                let l = d.get(&mut lo[c * 16 + h]);
                out[i] = ((h << 4) | l) as u8;
            }
        });
        check(&out, "V2");
        rows[2].bytes += v2.len() as u64;
        rows[2].secs += secs;
        // V3
        let t3 = tables(&ctxs, &syms);
        let v3 = rans_enc(&t3, &ctxs, &syms);
        let (secs, _) = best(rounds, || {
            let mut d = RansDec::new(&v3);
            for i in 0..n {
                out[i] = d.get(&t3, ctxs[i] as usize);
            }
        });
        check(&out, "V3");
        rows[3].bytes += v3.len() as u64 + t3.table_bits.div_ceil(8);
        rows[3].secs += secs;
        // V4
        let mut fp = vec![ONE / 2; CTX * 2];
        let mut e = BinEnc::new();
        let mut prev = 1usize;
        for (p, z) in flags.iter().enumerate() {
            e.bit(&mut fp[ctxs[3 * p] as usize * 2 + prev], *z);
            prev = usize::from(*z);
        }
        let v4f = e.finish();
        let t4 = tables(&nz_ctx, &nz_sym);
        let v4s = rans_enc(&t4, &nz_ctx, &nz_sym);
        let (secs, _) = best(rounds, || {
            let mut fp = vec![ONE / 2; CTX * 2];
            let mut d = BinDec::new(&v4f);
            let mut r = (!nz_sym.is_empty()).then(|| RansDec::new(&v4s));
            let mut prev = 1usize;
            for p in 0..n / 3 {
                let z = d.bit(&mut fp[ctxs[3 * p] as usize * 2 + prev]);
                prev = usize::from(z);
                for i in 3 * p..3 * p + 3 {
                    out[i] = match (&mut r, z) {
                        (Some(r), false) => r.get(&t4, ctxs[i] as usize),
                        _ => 0,
                    };
                }
            }
        });
        check(&out, "V4");
        rows[4].bytes += (v4f.len() + v4s.len()) as u64 + t4.table_bits.div_ceil(8);
        rows[4].secs += secs;
        eprintln!(
            "brick {brick}: {} px, v0 {} B, stored {} B",
            px,
            v0.len(),
            bytes.len()
        );
    }
    println!(
        "file={path} bricks={} pixels={pixels} symbols={symbols_total} nonzero_pixels={:.2}% stored_bytes={stored}",
        chosen.len(),
        100.0 * nonzero as f64 / pixels as f64
    );
    let full = 1e9 * full_secs / pixels as f64;
    let v0 = 1e9 * rows[0].secs / pixels as f64;
    println!(
        "real decoder: {full:.2} ns/px; V0 colour stream {v0:.2} ns/px = {:.1}% of it",
        100.0 * v0 / full
    );
    println!("variant\tsteps\tbytes\tsize_vs_v0\tbits_per_px\tcolour_ns_per_px\tcolour_speedup\tprojected_brick_ns_per_px\tprojected_brick_speedup");
    for (i, r) in rows.iter().enumerate() {
        let ns = 1e9 * r.secs / pixels as f64;
        let projected = full - v0 + ns;
        println!(
            "{}\t{}\t{}\t{:+.2}%\t{:.3}\t{:.2}\t{:.2}x\t{:.2}\t{:.2}x",
            names[i],
            steps_name[i],
            r.bytes,
            100.0 * (r.bytes as f64 / rows[0].bytes as f64 - 1.0),
            8.0 * r.bytes as f64 / pixels as f64,
            ns,
            rows[0].secs / r.secs,
            projected,
            full / projected
        );
    }
}
