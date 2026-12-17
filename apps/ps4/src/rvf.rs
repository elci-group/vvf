//! Decoder of the decode-oriented lossless prototype ("RVF", PS4 60 fps
//! study, docs/evidence/ps4-fastmode). Per 8×8 block: copied from the
//! previous frame, spatial median prediction, or the previous frame plus the
//! median of the neighbours' change (VVF's block-samples predictors). Per
//! sample: the residual modulo 256 in RCT space (green, red − green,
//! blue − green), folded to 0..=255 and coded with static per-frame rANS
//! tables chosen by the channel and its neighbours' activity bucket. Each
//! channel has its own rANS state, so the three decode chains are
//! independent.
//!
//! File: "RVF1", then width, height, frames and probability bits (u32 LE);
//! per frame, 49 tables of 256 u16 frequencies (48 sample contexts, then the
//! block-mode context), the payload length (u32) and the payload.

/// Fine activity buckets per channel.
pub const BUCKETS: usize = 16;
const CTX: usize = 3 * BUCKETS;
const BLOCK: usize = 8;
const WAYS: usize = 3;
const L: u32 = 1 << 23;

#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    pub frames: usize,
    pub m_bits: u32,
}

pub fn header(inp: &[u8]) -> Result<Header, &'static str> {
    if inp.len() < 20 || &inp[..4] != b"RVF1" {
        return Err("not an RVF1 file");
    }
    let u = |o: usize| u32::from_le_bytes([inp[o], inp[o + 1], inp[o + 2], inp[o + 3]]) as usize;
    let h = Header { width: u(4), height: u(8), frames: u(12), m_bits: u(16) as u32 };
    if h.width == 0 || h.height == 0 || h.width > 3840 || h.height > 2160 || !(10..=12).contains(&h.m_bits) {
        return Err("RVF header out of range");
    }
    Ok(h)
}

static FINE: [u8; 162] = {
    let mut t = [0u8; 162];
    let mut s = 0;
    while s < 162 {
        t[s] = match s {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4..=5 => 4,
            6..=7 => 5,
            8..=10 => 6,
            11..=14 => 7,
            15..=20 => 8,
            21..=28 => 9,
            29..=40 => 10,
            41..=56 => 11,
            57..=80 => 12,
            81..=112 => 13,
            113..=160 => 14,
            _ => 15,
        };
        s += 1;
    }
    t
};

/// A context's decode table, in one of the layouts the benchmark compares.
pub trait Layout: Sized {
    const NAME: &'static str;
    fn build(freqs: &[u16; 256], m_bits: u32) -> Result<Self, &'static str>;
    /// Decodes one symbol from state `x`, refilling from `data` at `pos`.
    fn step<const MB: u32>(&self, x: &mut u32, data: &[u8], pos: &mut usize) -> u32;
}

#[inline(always)]
fn refill(x: &mut u32, data: &[u8], pos: &mut usize) {
    // At most two bytes: a state of at least 2^23 decodes to at least 2^11.
    if *x < L {
        *x = (*x << 8) | u32::from(data.get(*pos).copied().unwrap_or(0));
        *pos += 1;
        if *x < L {
            *x = (*x << 8) | u32::from(data.get(*pos).copied().unwrap_or(0));
            *pos += 1;
        }
    }
}

/// One 4-byte entry per slot: symbol, frequency − 1 and the slot's offset
/// in its symbol's range (12-bit tables: 16 KB per context).
pub struct Packed {
    e: Vec<u32>,
}

impl Layout for Packed {
    const NAME: &'static str = "packed";
    fn build(freqs: &[u16; 256], m_bits: u32) -> Result<Self, &'static str> {
        if m_bits > 12 {
            return Err("packed tables need at most 12 bits");
        }
        let mut e = vec![0u32; 1 << m_bits];
        let mut cum = 0usize;
        for (s, &f) in freqs.iter().enumerate() {
            let f = usize::from(f);
            let end = cum + f;
            if end > e.len() {
                return Err("RVF table sum");
            }
            for (j, slot) in e[cum..end].iter_mut().enumerate() {
                *slot = s as u32 | (((f - 1) as u32 & 0xfff) << 8) | ((j as u32) << 20);
            }
            cum = end;
        }
        if cum != e.len() {
            return Err("RVF table sum");
        }
        Ok(Packed { e })
    }
    #[inline(always)]
    fn step<const MB: u32>(&self, x: &mut u32, data: &[u8], pos: &mut usize) -> u32 {
        let e = self.e[(*x & ((1 << MB) - 1)) as usize];
        *x = (((e >> 8) & 0xfff) + 1) * (*x >> MB) + (e >> 20);
        refill(x, data, pos);
        e & 0xff
    }
}

/// A one-byte symbol per slot, then per symbol frequency − 1 and its
/// cumulative frequency (12-bit tables: 4 KB + 1 KB per context).
pub struct Split {
    sym: Vec<u8>,
    fc: [u32; 256],
}

impl Layout for Split {
    const NAME: &'static str = "split";
    fn build(freqs: &[u16; 256], m_bits: u32) -> Result<Self, &'static str> {
        let mut sym = vec![0u8; 1 << m_bits];
        let mut fc = [0u32; 256];
        let mut cum = 0usize;
        for (s, &f) in freqs.iter().enumerate() {
            let f = usize::from(f);
            let end = cum + f;
            if end > sym.len() {
                return Err("RVF table sum");
            }
            if f > 0 {
                fc[s] = (f as u32 - 1) | ((cum as u32) << 16);
            }
            sym[cum..end].fill(s as u8);
            cum = end;
        }
        if cum != sym.len() {
            return Err("RVF table sum");
        }
        Ok(Split { sym, fc })
    }
    #[inline(always)]
    fn step<const MB: u32>(&self, x: &mut u32, data: &[u8], pos: &mut usize) -> u32 {
        let slot = *x & ((1 << MB) - 1);
        let s = self.sym[slot as usize];
        let e = self.fc[usize::from(s)];
        *x = ((e & 0xffff) + 1) * (*x >> MB) + slot - (e >> 16);
        refill(x, data, pos);
        u32::from(s)
    }
}

#[inline(always)]
fn unfold(u: u32) -> i32 {
    if u & 1 == 0 {
        (u >> 1) as i32
    } else {
        -(((u + 1) >> 1) as i32)
    }
}

#[inline(always)]
fn med4(a: [i32; 4], b: [i32; 4], c: [i32; 4]) -> [i32; 4] {
    std::array::from_fn(|k| (a[k] + b[k] - c[k]).max(a[k].min(b[k])).min(a[k].max(b[k])))
}

#[inline(always)]
fn spread4(a: [i32; 4], b: [i32; 4], c: [i32; 4]) -> [i32; 4] {
    std::array::from_fn(|k| (a[k].max(b[k]).max(c[k]) - a[k].min(b[k]).min(c[k])).min(161))
}

fn read_u32(inp: &[u8], at: &mut usize) -> Result<u32, &'static str> {
    let b = inp.get(*at..*at + 4).ok_or("RVF truncated")?;
    *at += 4;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Decodes one frame at `at` into `cur` (transformed samples, a fourth lane
/// unused), predicting from `prev`.
fn decode_frame<T: Layout, const MB: u32>(
    inp: &[u8],
    at: &mut usize,
    cur: &mut [[i32; 4]],
    prev: &[[i32; 4]],
    w: usize,
    h: usize,
    first: bool,
    modes: &mut Vec<u8>,
) -> Result<(), &'static str> {
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let mut tables: Vec<T> = Vec::with_capacity(CTX + 1);
    for _ in 0..=CTX {
        let raw = inp.get(*at..*at + 512).ok_or("RVF truncated")?;
        *at += 512;
        let freqs: [u16; 256] = std::array::from_fn(|s| u16::from_le_bytes([raw[2 * s], raw[2 * s + 1]]));
        tables.push(T::build(&freqs, MB)?);
    }
    let n = read_u32(inp, at)? as usize;
    let data = inp.get(*at..*at + n).ok_or("RVF truncated")?;
    *at += n;
    let mut pos = 0usize;
    let mut x = [0u32; WAYS];
    for state in x.iter_mut() {
        for _ in 0..4 {
            *state = (*state << 8) | u32::from(*data.get(pos).ok_or("RVF truncated")?);
            pos += 1;
        }
    }
    modes.clear();
    modes.resize(bw * bh, 1);
    for (i, m) in modes.iter_mut().enumerate() {
        *m = tables[CTX].step::<MB>(&mut x[i % WAYS], data, &mut pos) as u8;
    }
    let (t0, t1, t2) = (&tables[0..BUCKETS], &tables[BUCKETS..2 * BUCKETS], &tables[2 * BUCKETS..CTX]);
    let zero = [0i32; 4];
    for y in 0..h {
        let (done, rest) = cur.split_at_mut(y * w);
        let row = &mut rest[..w];
        let up: &[[i32; 4]] = if y > 0 { &done[(y - 1) * w..] } else { &[] };
        let prow = &prev[y * w..(y + 1) * w];
        let pup: &[[i32; 4]] = if y > 0 { &prev[(y - 1) * w..y * w] } else { &[] };
        let mrow = &modes[(y / BLOCK) * bw..(y / BLOCK + 1) * bw];
        let mut xx = 0;
        while xx < w {
            let m = mrow[xx / BLOCK];
            let end = (xx + BLOCK).min(w);
            if m == 0 {
                row[xx..end].copy_from_slice(&prow[xx..end]);
                xx = end;
                continue;
            }
            let temporal = m == 2 && !first;
            for i in xx..end {
                let (a, b, c, base) = if !temporal {
                    let l = if i > 0 { row[i - 1] } else { zero };
                    if y > 0 {
                        let u = up[i];
                        let ul = if i > 0 { up[i - 1] } else { u };
                        (if i > 0 { l } else { u }, u, ul, zero)
                    } else {
                        (l, l, l, zero)
                    }
                } else {
                    let d = |n: [i32; 4], o: [i32; 4]| -> [i32; 4] { std::array::from_fn(|k| n[k] - o[k]) };
                    let l = if i > 0 { d(row[i - 1], prow[i - 1]) } else { zero };
                    if y > 0 {
                        let u = d(up[i], pup[i]);
                        let ul = if i > 0 { d(up[i - 1], pup[i - 1]) } else { u };
                        (if i > 0 { l } else { u }, u, ul, prow[i])
                    } else {
                        (l, l, l, prow[i])
                    }
                };
                let md = med4(a, b, c);
                let sp = spread4(a, b, c);
                let r0 = t0[usize::from(FINE[sp[0] as usize])].step::<MB>(&mut x[0], data, &mut pos);
                let r1 = t1[usize::from(FINE[sp[1] as usize])].step::<MB>(&mut x[1], data, &mut pos);
                let r2 = t2[usize::from(FINE[sp[2] as usize])].step::<MB>(&mut x[2], data, &mut pos);
                let g = (base[0] + md[0] + unfold(r0)) & 255;
                let r = (g + base[1] + md[1] + unfold(r1)) & 255;
                let b = (g + base[2] + md[2] + unfold(r2)) & 255;
                row[i] = [g, r - g, b - g, 0];
            }
            xx = end;
        }
    }
    if pos > data.len() {
        return Err("RVF payload truncated");
    }
    Ok(())
}

fn decode_all<T: Layout, const MB: u32>(
    inp: &[u8],
    limit: usize,
    each: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<usize, &'static str> {
    let h = header(inp)?;
    let (w, ht) = (h.width, h.height);
    let mut prev = vec![[0i32; 4]; w * ht];
    let mut cur = prev.clone();
    let mut rgb = vec![0u8; w * ht * 3];
    let mut modes = Vec::new();
    let mut at = 20;
    let frames = h.frames.min(limit);
    for f in 0..frames {
        decode_frame::<T, MB>(inp, &mut at, &mut cur, &prev, w, ht, f == 0, &mut modes)?;
        for (t, out) in cur.iter().zip(rgb.chunks_exact_mut(3)) {
            out[0] = (t[0] + t[1]) as u8;
            out[1] = t[0] as u8;
            out[2] = (t[0] + t[2]) as u8;
        }
        if !each(&rgb) {
            return Ok(f + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Ok(frames)
}

/// Decodes up to `limit` frames with the named table layout ("packed" or
/// "split"), passing each RGB frame to `each`, which returns false to stop.
/// Returns the frames decoded.
pub fn decode(
    inp: &[u8],
    layout: &str,
    limit: usize,
    each: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<usize, &'static str> {
    let h = header(inp)?;
    match (layout, h.m_bits) {
        ("packed", 12) => decode_all::<Packed, 12>(inp, limit, each),
        ("packed", 11) => decode_all::<Packed, 11>(inp, limit, each),
        ("packed", 10) => decode_all::<Packed, 10>(inp, limit, each),
        ("split", 12) => decode_all::<Split, 12>(inp, limit, each),
        ("split", 11) => decode_all::<Split, 11>(inp, limit, each),
        ("split", 10) => decode_all::<Split, 10>(inp, limit, each),
        _ => Err("RVF layout"),
    }
}

/// The layouts the benchmark times, by name.
pub const LAYOUTS: [&str; 2] = [Packed::NAME, Split::NAME];
