//! Compression cost of exact resolution layers (VVF decoder policy, PS4
//! study). Static per-frame entropy (bits) per context, plus table bytes, of:
//!   single: full resolution as the RVF prototype codes it;
//!   base:   the exact half-resolution picture (rounded 2x2 RGB mean);
//!   refine: full resolution given the base, in variants:
//!     a: MED residuals, LL not used; 4th pixel by its 2-bit sum remainder
//!     b: as a, contexts also by the quantised (block mean - MED) gap
//!     c: as b, prediction moved halfway towards the block-mean estimate
//! `layer-probe SRC.rgbv FRAMES`
use std::io::Read;

const BUCKETS: usize = 16;
const BLOCK: usize = 8;

fn med(a: i32, b: i32, c: i32) -> i32 { (a + b - c).max(a.min(b)).min(a.max(b)) }
fn fine(s: i32) -> usize {
    match s { 0 => 0, 1 => 1, 2 => 2, 3 => 3, 4..=5 => 4, 6..=7 => 5, 8..=10 => 6, 11..=14 => 7, 15..=20 => 8,
        21..=28 => 9, 29..=40 => 10, 41..=56 => 11, 57..=80 => 12, 81..=112 => 13, 113..=160 => 14, _ => 15 }
}
fn bucket(a: i32, b: i32, c: i32) -> usize { fine(a.max(b).max(c) - a.min(b).min(c)) }
fn rct(p: [u8; 3]) -> [i32; 3] { let g = p[1] as i32; [g, p[0] as i32 - g, p[2] as i32 - g] }
fn fold(r: i32) -> usize { let r = r.rem_euclid(256); let s = if r < 128 { r } else { r - 256 }; if s >= 0 { 2 * s as usize } else { (-2 * s - 1) as usize } }

/// Per-context symbol counts of one frame and layer.
struct Hist { counts: Vec<[u32; 256]> }
impl Hist {
    fn new(ctx: usize) -> Self { Hist { counts: vec![[0; 256]; ctx] } }
    fn add(&mut self, c: usize, s: usize) { self.counts[c][s] += 1; }
    /// Static code length in bytes, with each used table's cost (a 256-bit
    /// used mask and 12 bits per used symbol, as RVF counts it).
    fn bytes(&self) -> f64 {
        let mut bits = 0f64;
        for t in &self.counts {
            let n: u64 = t.iter().map(|&c| c as u64).sum();
            if n == 0 { continue; }
            let used = t.iter().filter(|&&c| c > 0).count();
            for &c in t.iter() { if c > 0 { bits += c as f64 * (n as f64 / c as f64).log2(); } }
            bits += if used <= 1 { 16.0 } else { 256.0 + 12.0 * used as f64 };
        }
        bits / 8.0
    }
}

/// Neighbour inputs (a, b, c) and base of pixel (x, y) in a frame of
/// transformed samples `cur` (coded so far) with `prev`, spatial or temporal.
fn inputs(cur: &[[i32; 3]], prev: &[[i32; 3]], w: usize, x: usize, y: usize, temporal: bool) -> ([i32; 3], [i32; 3], [i32; 3], [i32; 3]) {
    let i = y * w + x;
    let v = |j: usize| if temporal { let (n, o) = (cur[j], prev[j]); [n[0] - o[0], n[1] - o[1], n[2] - o[2]] } else { cur[j] };
    let base = if temporal { prev[i] } else { [0; 3] };
    let (a, b, c) = if x > 0 && y > 0 { (v(i - 1), v(i - w), v(i - w - 1)) }
        else if y > 0 { let u = v(i - w); (u, u, u) }
        else if x > 0 { let l = v(i - 1); (l, l, l) } else { ([0; 3], [0; 3], [0; 3]) };
    (a, b, c, base)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut src = Vec::new();
    std::fs::File::open(&a[1]).unwrap().read_to_end(&mut src).unwrap();
    let u = |o: usize| u32::from_le_bytes(src[o..o + 4].try_into().unwrap()) as usize;
    let (w, h) = (u(4), u(8));
    let n: usize = a[2].parse().unwrap();
    let (hw, hh) = (w / 2, h / 2);
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let mut prev_full: Vec<[i32; 3]> = Vec::new();
    let mut prev_rgb: Vec<[u8; 3]> = Vec::new();
    let mut prev_ll: Vec<[i32; 3]> = Vec::new();
    let mut tot = [0f64; 6];
    let (mut tot_wave, mut tot_wll) = (0f64, 0f64);
    let mut prev_bands: Vec<Vec<[i32; 3]>> = Vec::new(); // single, base, refine a, b, c, modes
    for f in 0..n {
        let raw = &src[24 + f * w * h * 3..24 + (f + 1) * w * h * 3];
        let rgb: Vec<[u8; 3]> = raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        let full: Vec<[i32; 3]> = rgb.iter().map(|&p| rct(p)).collect();
        // Exact half resolution: rounded mean of each 2x2 block, per RGB channel.
        let ll_rgb: Vec<[u8; 3]> = (0..hw * hh).map(|k| {
            let (x, y) = (2 * (k % hw), 2 * (k / hw));
            std::array::from_fn(|c| {
                let s: u32 = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].iter().map(|&(xx, yy)| rgb[yy * w + xx][c] as u32).sum();
                ((s + 2) / 4) as u8
            })
        }).collect();
        let ll: Vec<[i32; 3]> = ll_rgb.iter().map(|&p| rct(p)).collect();
        let first = f == 0;
        // Block modes on full resolution: 0 copy, 1 spatial, 2 temporal.
        let mut modes = vec![1u8; bw * bh];
        if !first {
            for by in 0..bh { for bx in 0..bw {
                let (mut same, mut ss, mut st) = (true, 0u64, 0u64);
                for y in by * BLOCK..((by + 1) * BLOCK).min(h) { for x in bx * BLOCK..((bx + 1) * BLOCK).min(w) {
                    let i = y * w + x;
                    same &= rgb[i] == prev_rgb[i];
                    for (t, acc) in [(false, &mut ss), (true, &mut st)] {
                        let (pa, pb, pc, base) = inputs(&full, &prev_full, w, x, y, t);
                        for ch in 0..3 { *acc += fold(full[i][ch] - base[ch] - med(pa[ch], pb[ch], pc[ch])) as u64; }
                    }
                } }
                modes[by * bw + bx] = if same { 0 } else if st <= ss { 2 } else { 1 };
            } }
        }
        let mut mh = Hist::new(1);
        for &m in &modes { mh.add(0, m as usize); }
        let mode = |x: usize, y: usize| modes[(y / BLOCK) * bw + x / BLOCK];
        // Single layer.
        let mut single = Hist::new(3 * BUCKETS);
        for y in 0..h { for x in 0..w {
            let m = mode(x, y); if m == 0 { continue; }
            let (pa, pb, pc, base) = inputs(&full, &prev_full, w, x, y, m == 2);
            for ch in 0..3 { single.add(ch * BUCKETS + bucket(pa[ch], pb[ch], pc[ch]), fold(full[y * w + x][ch] - base[ch] - med(pa[ch], pb[ch], pc[ch]))); }
        } }
        // Base layer: the half-resolution picture, modes from its 8x8 block.
        let mut base_h = Hist::new(3 * BUCKETS);
        for y in 0..hh { for x in 0..hw {
            let m = mode(2 * x, 2 * y); if m == 0 { continue; }
            let (pa, pb, pc, bs) = inputs(&ll, &prev_ll, hw, x, y, m == 2);
            for ch in 0..3 { base_h.add(ch * BUCKETS + bucket(pa[ch], pb[ch], pc[ch]), fold(ll[y * hw + x][ch] - bs[ch] - med(pa[ch], pb[ch], pc[ch]))); }
        } }
        // Refinement variants. Contexts: a 48; b, c 48 x 5 gap levels; the
        // fourth pixel's remainder: 3 RGB channels x 16 buckets (one table set).
        let gap_level = |d: i32| -> usize { match d { i32::MIN..=-6 => 0, -5..=-2 => 1, -1..=1 => 2, 2..=5 => 3, _ => 4 } };
        let mut ra = Hist::new(3 * BUCKETS);
        let mut rb = Hist::new(3 * BUCKETS * 5);
        let mut rc = Hist::new(3 * BUCKETS * 5);
        let mut r4 = Hist::new(3 * BUCKETS);
        for y in 0..h { for x in 0..w {
            let m = mode(x, y); if m == 0 { continue; }
            let i = y * w + x;
            let k = (y / 2) * hw + x / 2;
            let (pa, pb, pc, base) = inputs(&full, &prev_full, w, x, y, m == 2);
            if x % 2 == 1 && y % 2 == 1 {
                // Fourth pixel: the block's RGB sum is 4*LL-2 .. 4*LL+1; code
                // the true sum's offset against the one MED would imply.
                for c in 0..3 {
                    let lo = 4 * ll_rgb[k][c] as i32 - 2;
                    let known: i32 = [i - 1, i - w, i - w - 1].iter().map(|&j| rgb[j][c] as i32).sum();
                    // MED prediction of this channel in RGB.
                    let g = |j: usize| rgb[j][c] as i32;
                    let pred = if m == 2 {
                        let d = |j: usize| g(j) - prev_rgb[j][c] as i32;
                        prev_rgb[i][c] as i32 + med(d(i - 1), d(i - w), d(i - w - 1))
                    } else { med(g(i - 1), g(i - w), g(i - w - 1)) };
                    let r_true = known + rgb[i][c] as i32 - lo;
                    let r_pred = (known + pred - lo).clamp(0, 3);
                    let b = bucket(g(i - 1), g(i - w), g(i - w - 1));
                    r4.add(c * BUCKETS + b, ((r_true - r_pred) & 3) as usize);
                }
                continue;
            }
            for ch in 0..3 {
                let p = base[ch] + med(pa[ch], pb[ch], pc[ch]);
                let bk = bucket(pa[ch], pb[ch], pc[ch]);
                let v = full[i][ch];
                ra.add(ch * BUCKETS + bk, fold(v - p));
                let gap = ll[k][ch] - p;
                rb.add((ch * BUCKETS + bk) * 5 + gap_level(gap), fold(v - p));
                let pc2 = p + gap / 2;
                rc.add((ch * BUCKETS + bk) * 5 + gap_level(gap), fold(v - pc2));
            }
        } }
        // Integer Haar (S-transform) per RCT channel: rows then columns.
        // LL is the exact half-resolution picture; HL, LH, HH the details.
        let mut bands: Vec<Vec<[i32; 3]>> = vec![vec![[0; 3]; hw * hh]; 4];
        for k in 0..hw * hh {
            let (x, y) = (2 * (k % hw), 2 * (k / hw));
            let (p00, p01, p10, p11) = (full[y * w + x], full[y * w + x + 1], full[(y + 1) * w + x], full[(y + 1) * w + x + 1]);
            for ch in 0..3 {
                let (l0, h0) = ((p00[ch] + p01[ch]).div_euclid(2), p00[ch] - p01[ch]);
                let (l1, h1) = ((p10[ch] + p11[ch]).div_euclid(2), p10[ch] - p11[ch]);
                bands[0][k][ch] = (l0 + l1).div_euclid(2);
                bands[1][k][ch] = l0 - l1;
                bands[2][k][ch] = (h0 + h1).div_euclid(2);
                bands[3][k][ch] = h0 - h1;
            }
        }
        // Each band coded as a picture: its block's mode, MED in the band,
        // temporal from the previous frame's band. Contexts per band.
        let mut wave = Hist::new(4 * 3 * BUCKETS * 4);
        // Residuals of detail bands are wider than a byte: fold to 512 symbols
        // by coding the low 8 bits (exact here: entropy of the full value is
        // counted through two contexts when out of range).
        let mut wide = 0f64;
        for (bi, band) in bands.iter().enumerate() {
            let pb: &[[i32; 3]] = if first { band } else { &prev_bands[bi] };
            for y in 0..hh { for x in 0..hw {
                let m = mode(2 * x, 2 * y); if m == 0 { continue; }
                let (pa, pbb, pc, bs) = inputs(band, pb, hw, x, y, m == 2 && !first);
                for ch in 0..3 {
                    let r = band[y * hw + x][ch] - bs[ch] - med(pa[ch], pbb[ch], pc[ch]);
                    // LL activity at this position (its spatial spread), in 4 levels.
                    let ll = &bands[0];
                    let i = y * hw + x;
                    let (la, lb, lc) = if x > 0 && y > 0 { (ll[i - 1][ch], ll[i - hw][ch], ll[i - hw - 1][ch]) } else { (ll[i][ch], ll[i][ch], ll[i][ch]) };
                    let lr = if x + 1 < hw { ll[i + 1][ch] } else { ll[i][ch] };
                    let ld = if y + 1 < hh { ll[i + hw][ch] } else { ll[i][ch] };
                    let act = [la, lb, lc, lr, ld].iter().map(|v| (v - ll[i][ch]).abs()).max().unwrap();
                    let lvl = match act { 0..=1 => 0, 2..=4 => 1, 5..=12 => 2, _ => 3 };
                    let c = ((bi * 3 + ch) * BUCKETS + bucket(pa[ch], pbb[ch], pc[ch])) * 4 + if bi == 0 { 0 } else { lvl };
                    if (-128..128).contains(&r) { wave.add(c, fold(r)); } else { wave.add(c, 255); wide += 10.0; }
                }
            } }
        }
        let wave_bytes = wave.bytes() + wide / 8.0;
        let ll_bytes = { let mut hb = Hist::new(3 * BUCKETS);
            let pb: &[[i32; 3]] = if first { &bands[0] } else { &prev_bands[0] };
            for y in 0..hh { for x in 0..hw { let m = mode(2 * x, 2 * y); if m == 0 { continue; }
                let (pa, pbb, pc, bs) = inputs(&bands[0], pb, hw, x, y, m == 2 && !first);
                for ch in 0..3 { hb.add(ch * BUCKETS + bucket(pa[ch], pbb[ch], pc[ch]), fold(bands[0][y * hw + x][ch] - bs[ch] - med(pa[ch], pbb[ch], pc[ch]))); } } }
            hb.bytes() };
        tot_wave += wave_bytes; tot_wll += ll_bytes;
        prev_bands = bands;
        let r = [single.bytes(), base_h.bytes(), ra.bytes() + r4.bytes(), rb.bytes() + r4.bytes(), rc.bytes() + r4.bytes(), mh.bytes()];
        for j in 0..6 { tot[j] += r[j]; }
        prev_full = full; prev_rgb = rgb; prev_ll = ll;
    }
    let mb = |b: f64| b / n as f64 / 1e6;
    let modes = mb(tot[5]);
    println!("frames {n}, MB/frame (modes {modes:.4} counted once, in the base layer)");
    println!("single layer          {:.4}", mb(tot[0]) + modes);
    println!("base (half res)       {:.4}", mb(tot[1]) + modes);
    for (j, name) in [(2, "a"), (3, "b"), (4, "c")] {
        let total = mb(tot[1] + tot[j]) + modes;
        println!("refine {name}  {:.4}  base+refine {:.4}  vs single {:+.2}%", mb(tot[j]), total, 100.0 * (total / (mb(tot[0]) + modes) - 1.0));
    }
    let wt = mb(tot_wave) + modes;
    println!("haar: LL {:.4}, all four bands {:.4}  vs single {:+.2}%", mb(tot_wll) + modes, wt, 100.0 * (wt / (mb(tot[0]) + modes) - 1.0));
}
