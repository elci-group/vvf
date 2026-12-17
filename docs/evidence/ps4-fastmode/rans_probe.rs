//! Prototype of a decode-oriented lossless mode for VVF (PS4 60 fps study).
//! Per 8x8 block: copy, spatial MED or temporal MED-of-change (VVF's
//! predictors, chosen by the encoder). Per sample: residual mod 256 in RCT
//! space, coded with static per-frame rANS tables (12-bit) selected by the
//! channel and the activity bucket of its neighbours; 4 interleaved states.
//! `encode SRC.rgbv OUT N` / `decode IN OUT.rgb`.
#[path = "/home/sal/vvf/apps/ps4/src/rvf.rs"]
mod rvf;
use std::io::{Read, Write};

const M_BITS: u32 = match option_env!("RVF_M_BITS") { Some(_) => 11, None => 12 };
const M: u32 = 1 << M_BITS;
const L: u32 = 1 << 23;
const BUCKETS: usize = 16;
const CTX: usize = 3 * BUCKETS;
const BLOCK: usize = 8;
const WAYS: usize = 3;

#[inline(always)]
fn med(a: i32, b: i32, c: i32) -> i32 {
    (a + b - c).max(a.min(b)).min(a.max(b))
}
static FINE: [u8; 162] = {
    let mut t = [0u8; 162];
    let mut s = 0;
    while s < 162 {
        t[s] = match s { 0 => 0, 1 => 1, 2 => 2, 3 => 3, 4..=5 => 4, 6..=7 => 5, 8..=10 => 6,
            11..=14 => 7, 15..=20 => 8, 21..=28 => 9, 29..=40 => 10, 41..=56 => 11, 57..=80 => 12,
            81..=112 => 13, 113..=160 => 14, _ => 15 };
        s += 1;
    }
    t
};
#[inline(always)]
fn bucket(a: i32, b: i32, c: i32) -> usize {
    let spread = a.max(b).max(c) - a.min(b).min(c);
    FINE[spread.min(161) as usize] as usize
}
#[inline(always)]
fn rct(p: [u8; 3]) -> [i32; 3] {
    let g = p[1] as i32;
    [g, p[0] as i32 - g, p[2] as i32 - g]
}

/// Planar-free frame of transformed samples, i16 per channel.
#[derive(Clone)]
struct Frame { w: usize, h: usize, t: Vec<[i16; 3]> }

/// The prediction and context of every channel of pixel (x, y), given the
/// current frame so far and the previous frame, for block mode 1 (spatial)
/// or 2 (temporal).
#[inline(always)]
fn predict(cur: &[[i16; 3]], prev: &[[i16; 3]], w: usize, x: usize, y: usize, temporal: bool) -> ([i32; 3], [usize; 3]) {
    let i = y * w + x;
    let at = |f: &[[i16; 3]], j: usize| { let v = f[j]; [v[0] as i32, v[1] as i32, v[2] as i32] };
    let (mut p, mut k) = ([0i32; 3], [0usize; 3]);
    if !temporal {
        let (a, b, c) = if x > 0 && y > 0 { (at(cur, i - 1), at(cur, i - w), at(cur, i - w - 1)) }
            else if y > 0 { let u = at(cur, i - w); (u, u, u) }
            else if x > 0 { let l = at(cur, i - 1); (l, l, l) } else { ([0; 3], [0; 3], [0; 3]) };
        for ch in 0..3 { p[ch] = med(a[ch], b[ch], c[ch]); k[ch] = ch * BUCKETS + bucket(a[ch], b[ch], c[ch]); }
    } else {
        let d = |j: usize| { let (n, o) = (at(cur, j), at(prev, j)); [n[0] - o[0], n[1] - o[1], n[2] - o[2]] };
        let (a, b, c) = if x > 0 && y > 0 { (d(i - 1), d(i - w), d(i - w - 1)) }
            else if y > 0 { let u = d(i - w); (u, u, u) }
            else if x > 0 { let l = d(i - 1); (l, l, l) } else { ([0; 3], [0; 3], [0; 3]) };
        let base = at(prev, i);
        for ch in 0..3 { p[ch] = base[ch] + med(a[ch], b[ch], c[ch]); k[ch] = ch * BUCKETS + bucket(a[ch], b[ch], c[ch]); }
    }
    (p, k)
}
#[inline(always)]
fn fold(r: i32) -> u32 { let r = r.rem_euclid(256); let s = if r < 128 { r } else { r - 256 }; if s >= 0 { 2 * s as u32 } else { (-2 * s - 1) as u32 } }
#[inline(always)]
fn unfold(u: u32) -> i32 { if u & 1 == 0 { (u >> 1) as i32 } else { -(((u + 1) >> 1) as i32) } }

/// Normalise counts to sum M, every used symbol at least 1.
fn normalise(counts: &[u32; 256]) -> [u16; 256] {
    let total: u64 = counts.iter().map(|&c| c as u64).sum();
    let mut f = [0u16; 256];
    if total == 0 { f[0] = M as u16; return f; }
    let mut sum = 0i64;
    for s in 0..256 { if counts[s] > 0 { f[s] = ((counts[s] as u64 * M as u64 / total) as u16).max(1); sum += f[s] as i64; } }
    // Fix the total on the most frequent symbol(s).
    while sum != M as i64 {
        let best = (0..256).max_by_key(|&s| f[s]).unwrap();
        if sum > M as i64 { let d = (sum - M as i64).min(f[best] as i64 - 1); f[best] -= d as u16; sum -= d;
            if d == 0 { let s2 = (0..256).filter(|&s| f[s] > 1).next().unwrap(); f[s2] -= 1; sum -= 1; } }
        else { f[best] += (M as i64 - sum) as u16; sum = M as i64; }
    }
    f
}
/// Bytes to send a table: a 256-bit used mask, then 12-bit frequencies.
fn table_bytes(f: &[u16; 256]) -> usize { let used = f.iter().filter(|&&v| v > 0).count(); if used <= 1 { 2 } else { 32 + (used * 12 + 7) / 8 } }

fn encode_frame(cur: &Frame, prev: Option<&Frame>, src: &[[u8; 3]], out: &mut Vec<u8>) -> (usize, usize) {
    let (w, h) = (cur.w, cur.h);
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    // Block modes: 0 copy, 1 spatial, 2 temporal, by the smaller sum of folded residuals.
    let mut modes = vec![1u8; bw * bh];
    if let Some(prev) = prev {
        for by in 0..bh { for bx in 0..bw {
            let (mut same, mut ss, mut st) = (true, 0u64, 0u64);
            for y in by * BLOCK..((by + 1) * BLOCK).min(h) { for x in bx * BLOCK..((bx + 1) * BLOCK).min(w) {
                let i = y * w + x;
                same &= cur.t[i] == prev.t[i];
                let v = cur.t[i];
                let (ps, _) = predict(&cur.t, &prev.t, w, x, y, false);
                let (pt, _) = predict(&cur.t, &prev.t, w, x, y, true);
                for ch in 0..3 { ss += fold(v[ch] as i32 - ps[ch]) as u64; st += fold(v[ch] as i32 - pt[ch]) as u64; }
            } }
            modes[by * bw + bx] = if same { 0 } else if st <= ss { 2 } else { 1 };
        } }
    }
    let _ = src;
    // Symbols in decode order: block modes first (context CTX), then samples.
    let mut syms: Vec<(u16, u8, u8)> = Vec::with_capacity(w * h * 3 + modes.len());
    for (i, &m) in modes.iter().enumerate() { syms.push((CTX as u16, m, (i % WAYS) as u8)); }
    let empty = Frame { w, h, t: Vec::new() };
    let pt = prev.unwrap_or(&empty);
    for y in 0..h { for x in 0..w {
        let m = modes[(y / BLOCK) * bw + x / BLOCK];
        if m == 0 { continue; }
        let (p, k) = predict(&cur.t, &pt.t, w, x, y, m == 2);
        let v = cur.t[y * w + x];
        for ch in 0..3 { syms.push((k[ch] as u16, fold(v[ch] as i32 - p[ch]) as u8, ch as u8)); }
    } }
    let mut counts = vec![[0u32; 256]; CTX + 1];
    for &(c, s, _) in &syms { counts[c as usize][s as usize] += 1; }
    let freqs: Vec<[u16; 256]> = counts.iter().map(normalise).collect();
    let tables: usize = freqs.iter().map(table_bytes).sum();
    let cums: Vec<[u16; 257]> = freqs.iter().map(|f| { let mut c = [0u16; 257]; for s in 0..256 { c[s + 1] = c[s] + f[s]; } c }).collect();
    // rANS, reverse order, WAYS interleaved states.
    let mut bytes = Vec::with_capacity(w * h);
    let mut x = [L; WAYS];
    for &(c, s, k) in syms.iter().rev() {
        let k = k as usize;
        let f = freqs[c as usize][s as usize] as u32;
        let cum = cums[c as usize][s as usize] as u32;
        let max = ((L >> M_BITS) << 8) * f;
        while x[k] >= max { bytes.push(x[k] as u8); x[k] >>= 8; }
        x[k] = ((x[k] / f) << M_BITS) + (x[k] % f) + cum;
    }
    for k in (0..WAYS).rev() { for b in 0..4 { bytes.push((x[k] >> (8 * b)) as u8); } }
    bytes.reverse();
    // Frame record: tables (raw frequencies, the measured size is `tables`), payload.
    for f in &freqs { for &v in f.iter() { out.extend_from_slice(&v.to_le_bytes()); } }
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    (tables, bytes.len())
}


fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "encode" {
        let mut src = Vec::new(); std::fs::File::open(&a[2]).unwrap().read_to_end(&mut src).unwrap();
        let u = |o: usize| u32::from_le_bytes(src[o..o + 4].try_into().unwrap()) as usize;
        let (w, h) = (u(4), u(8));
        let n: usize = a[4].parse().unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(b"RVF1");
        out.extend_from_slice(&(w as u32).to_le_bytes()); out.extend_from_slice(&(h as u32).to_le_bytes()); out.extend_from_slice(&(n as u32).to_le_bytes()); out.extend_from_slice(&M_BITS.to_le_bytes());
        let mut prev: Option<Frame> = None;
        let (mut tb, mut pb) = (0usize, 0usize);
        for f in 0..n {
            let raw = &src[24 + f * w * h * 3..24 + (f + 1) * w * h * 3];
            let rgb: Vec<[u8; 3]> = raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
            let cur = Frame { w, h, t: rgb.iter().map(|&p| { let t = rct(p); [t[0] as i16, t[1] as i16, t[2] as i16] }).collect() };
            let (t, p) = encode_frame(&cur, prev.as_ref(), &rgb, &mut out);
            tb += t; pb += p;
            prev = Some(cur);
        }
        std::fs::write(&a[3], &out).unwrap();
        println!("frames {n} payload {:.3} MB/frame tables {:.1} KB/frame total {:.3} MB/frame", pb as f64 / n as f64 / 1e6, tb as f64 / n as f64 / 1e3, (pb + tb) as f64 / n as f64 / 1e6);
    } else {
        let inp = std::fs::read(&a[2]).unwrap();
        let mut o = std::io::BufWriter::new(std::fs::File::create(&a[3]).unwrap());
        let layout = a.get(4).map_or("split", |s| s.as_str());
        rvf::decode(&inp, layout, usize::MAX, &mut |rgb| o.write_all(rgb).unwrap()).unwrap();
    }
}
