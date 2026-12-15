//! VVF-AHD-001 P1: the real samples-brick decoder (research modes 11 and 12:
//! golomb8 block samples with 8×8 copy regions, no bias) in WGSL. One GPU
//! lane decodes one coded segment of one brick; lanes run concurrently.
//!
//! The kernel follows `vvf_container::coded` (`Samples::code`,
//! `code_blocks`, `Colours::code`, `code_residual_sized`, `RangeDecoder`)
//! step for step:
//! - the same range coder, 15-bit probabilities and adaptation;
//! - the same context formulas;
//! - in-place reconstruction;
//! - the same row buffers.
//!
//! The CPU reference is `decode_samples_range` itself. Before any rate is
//! reported, every frame of every lane is checked against it: a hash of
//! every frame, a full comparison of each segment's last frame, and the
//! coder's final byte position.
//!
//! Decoder registers persist between dispatches, so `--batch 1` decodes in
//! lockstep (one dispatch per frame, every lane advancing one frame), as a
//! progressive player would.
//!
//! ```text
//! cargo run --release -p vvf-accelerators --features gpu --example brick_gpu -- FILE.vvf \
//!     [--window W | --all] [--lanes N] [--batch F] [--workgroup G] [--repeats R] [--cpu] [--log FILE]
//! ```
//!
//! `--log FILE` appends `epoch_seconds pixels` after every timed dispatch (not the
//! verification pass), so a concurrent CPU decode can be matched against the GPU's
//! work over the same interval. `--gate FILE` holds every timed dispatch until FILE
//! exists (checked every 2 ms), so a script can switch decoding between CPU and GPU
//! (VVF-AHD-001 AHD-T).
//!
//! Attribution (VVF-AHD-002 G0):
//! - `--select SPEC` decodes a chosen list of the window's lanes, in that order, each with
//!   its own state: `I`, `IxN` (lane I, N times) and `A-B`, comma-separated.
//! - `--costs FILE` runs one extra exact pass with work counters and writes, per lane and
//!   frame, the range-coder bits, coded, zero and copied pixels, and the coded byte position;
//!   plus each lane's coded bytes and single-thread CPU decode time.
//! - `--pack-zeros` stores the per-pixel zero flags as bits (exact; 64 → 2 KiB per lane at
//!   128²), to measure what the state footprint costs.
//! - `--state-pad K` spaces the lanes' state K KiB further apart (untouched padding).
//! - `--models-wg` keeps each lane's 3,816 probability words in workgroup memory during a
//!   dispatch (copied in and out at its ends; exact; workgroup size 1 only), to measure
//!   what the probability round trips cost.
//! - `--opt LIST` selects exact rewrites of the coder (VVF-AHD-002 L2): `pre` loads each
//!   pixel's first probabilities for all channels together and each next one before the
//!   current bit is decided; `sel` decides a bit without branches; `norm` renormalises with
//!   two `if`s instead of a loop; `word` reads coded bytes a word at a time; `mul` tells the
//!   compiler the probability fits 16 bits; `compact` decodes the three channels in a loop
//!   and each residual as a state machine, so the coder is inlined a few times, not ~30;
//!   `guard` wraps the renormalisation loop in one test; `rows` stores the four row banks
//!   as one word per pixel instead of three; `batch` loads copy-span pixels four at a time
//!   before storing them; `carry` keeps the left and upper-left row values in registers;
//!   `block` loads a residual's probabilities in two groups instead of one per bit.
//!
//! ```text
//! ```
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vvf_container::coded::{coded_mode, decode_samples_range};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;
use wgpu::util::DeviceExt;

const SHADER: &str = r#"
struct Lane { byte_off: u32, byte_len: u32, width: u32, height: u32, frames: u32, state_off: u32, frame_off: u32, hash_off: u32 }
struct Params { lanes: u32, f0: u32, f1: u32, hash: u32, count_base: u32, three: u32, two: u32, p2: u32 }
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> lanes: array<Lane>;
@group(0) @binding(2) var<storage, read> bytes: array<u32>;
@group(0) @binding(3) var<storage, read_write> st: array<u32>;
@group(0) @binding(4) var<storage, read_write> fr: array<u32>;
@group(0) @binding(5) var<storage, read_write> regs: array<u32>;
@group(0) @binding(6) var<storage, read_write> hashes: array<u32>;

const SIZED: u32 = 0u;       // 2 sets × 3 channels × 16 buckets × 37 probabilities
const ZERO: u32 = 3552u;     // 256
const CHOICE: u32 = 3808u;   // 4
const COPYP: u32 = 3812u;    // 4
const LAST: u32 = 3816u;     // then: last per 16² block, zeros per pixel, copied per 8² region,
                             // row per block column, row_copy 2 × regions per row, 4 transformed rows
const HALF: u32 = 16384u;
const COUNT: bool = COUNTING;
const PACK: bool = PACKING;
const MWG: bool = MODELSWG;
const O_PRE: bool = OPTPRE;
const O_SEL: bool = OPTSEL;
const O_NORM: bool = OPTNORM;
const O_WORD: bool = OPTWORD;
const O_MUL: bool = OPTMUL;
const O_CMP: bool = OPTCMP;
const O_GUARD: bool = OPTGUARD;
const O_ROWS: bool = OPTROWS;
const RS: u32 = ROWSTRIDE;
const O_BATCH: bool = OPTBATCH;
const O_CARRY: bool = OPTCARRY;
const O_BLOCK: bool = OPTBLOCK;
var<private> wcache: u32;
var<private> widx: u32;
var<workgroup> mdl: array<u32, MDLWORDS>;
var<private> sbase: u32;

// Probability models: device memory, or (MWG) this lane's workgroup copy.
fn mget(i: u32) -> u32 {
    if MWG { return mdl[i - sbase]; }
    return st[i];
}
fn mset(i: u32, v: u32) {
    if MWG { mdl[i - sbase] = v; } else { st[i] = v; }
}

var<private> nbits: u32;
var<private> ncoded: u32;
var<private> nzero: u32;
var<private> ncopied: u32;

// Zero flags: one word per pixel, or (PACK) one bit.
fn zwords(pixels: u32) -> u32 {
    if PACK { return (pixels + 31u) / 32u; }
    return pixels;
}
fn zget(b: u32, i: u32) -> u32 {
    if PACK { return (st[b + (i >> 5u)] >> (i & 31u)) & 1u; }
    return st[b + i];
}
fn zset(b: u32, i: u32, v: u32) {
    if PACK {
        let k = b + (i >> 5u);
        let m = 1u << (i & 31u);
        if v == 1u { st[k] = st[k] | m; } else { st[k] = st[k] & ~m; }
    } else {
        st[b + i] = v;
    }
}

var<private> code: u32;
var<private> range: u32;
var<private> at: u32;
var<private> boff: u32;
var<private> blen: u32;
var<private> err: u32;

fn next_byte() -> u32 {
    if at >= blen { err = err | 1u; at = at + 1u; return 0u; }
    let i = boff + at;
    at = at + 1u;
    if O_WORD {
        let wi = i >> 2u;
        if wi != widx { widx = wi; wcache = bytes[wi]; }
        return (wcache >> ((i & 3u) * 8u)) & 255u;
    }
    return (bytes[i >> 2u] >> ((i & 3u) * 8u)) & 255u;
}

// One range-coder bit with its probability `p` already loaded from `pi`.
fn rbitp(pi: u32, p: u32) -> u32 {
    if COUNT { nbits = nbits + 1u; }
    var pm = p;
    if O_MUL { pm = p & 0xFFFFu; }
    let bound = (range >> 15u) * pm;
    var bit = 0u;
    if O_SEL {
        let one = code >= bound;
        bit = select(0u, 1u, one);
        code = select(code, code - bound, one);
        range = select(bound, range - bound, one);
        mset(pi, select(p + ((32768u - p) >> 5u), p - (p >> 5u), one));
    } else if code < bound {
        range = bound;
        mset(pi, p + ((32768u - p) >> 5u));
    } else {
        code = code - bound;
        range = range - bound;
        mset(pi, p - (p >> 5u));
        bit = 1u;
    }
    if O_NORM {
        // 15-bit probabilities adapted by 1/32 keep a range of at least 2^14 after a bit,
        // so two byte shifts always restore it to at least 2^24.
        if range < 16777216u {
            range = range << 8u;
            code = (code << 8u) | next_byte();
            if range < 16777216u {
                range = range << 8u;
                code = (code << 8u) | next_byte();
            }
        }
    } else if O_GUARD {
        // Renormalise about once every 8-14 bits: one test per bit instead of a loop entry.
        if range < 16777216u {
            loop {
                range = range << 8u;
                code = (code << 8u) | next_byte();
                if range >= 16777216u { break; }
            }
        }
    } else {
        loop {
            if range >= 16777216u { break; }
            range = range << 8u;
            code = (code << 8u) | next_byte();
        }
    }
    return bit;
}
fn rbit(pi: u32) -> u32 { return rbitp(pi, mget(pi)); }

fn rct(px: u32) -> vec3<i32> {
    let r = i32(px & 255u);
    let g = i32((px >> 8u) & 255u);
    let b = i32((px >> 16u) & 255u);
    return vec3<i32>(g, r - g, b - g);
}

fn med(a: vec3<i32>, b: vec3<i32>, c: vec3<i32>) -> vec3<i32> {
    return clamp(a + b - c, min(a, b), max(a, b));
}

fn fine1(a: i32, b: i32, c: i32) -> u32 {
    let s = u32(min(max(max(a, b), c) - min(min(a, b), c), 161));
    if s <= 3u { return s; }
    return 4u + u32(s >= 6u) + u32(s >= 8u) + u32(s >= 11u) + u32(s >= 15u) + u32(s >= 21u) + u32(s >= 29u)
        + u32(s >= 41u) + u32(s >= 57u) + u32(s >= 81u) + u32(s >= 113u) + u32(s >= 161u);
}

fn fine(a: vec3<i32>, b: vec3<i32>, c: vec3<i32>) -> vec3<u32> {
    return vec3<u32>(fine1(a.x, b.x, c.x), fine1(a.y, b.y, c.y), fine1(a.z, b.z, c.z));
}

fn coarse(f: u32) -> u32 {
    if f <= 3u { return f; }
    return min((f + 1u) / 2u + 1u, 7u);
}

// `code_residual_sized`, decoding: the residual modulo 256.
fn sized(m: u32) -> i32 {
    if rbit(m) == 1u { return 0; }
    let neg = rbit(m + 1u);
    var k = 0u;
    loop {
        if k >= 7u { break; }
        if rbit(m + 2u + k) == 0u { break; }
        k = k + 1u;
    }
    let base = 9u + k * (max(k, 1u) - 1u) / 2u;
    var v = 1u;
    for (var pos = 0u; pos < k; pos = pos + 1u) {
        v = (v << 1u) | rbit(m + base + pos);
    }
    var s = i32(v);
    if neg == 1u { s = -s; }
    return s & 255;
}

// `sized` with its probabilities loaded in two groups (O_BLOCK): zero, sign and the seven
// unary probabilities together, then, once the length is known, all its mantissa
// probabilities together. Each address is read once, before any store to it: exact.
fn sizedb(m: u32) -> i32 {
    let q0 = mget(m);
    let q1 = mget(m + 1u);
    let q2 = mget(m + 2u);
    if rbitp(m, q0) == 1u { return 0; }
    var q: array<u32, 6>;
    for (var i = 0u; i < 6u; i = i + 1u) { q[i] = mget(m + 3u + i); }
    let neg = rbitp(m + 1u, q1);
    var k = 0u;
    if rbitp(m + 2u, q2) == 1u {
        k = 1u;
        loop {
            if k >= 7u { break; }
            if rbitp(m + 2u + k, q[k - 1u]) == 0u { break; }
            k = k + 1u;
        }
    }
    let base = 9u + k * (max(k, 1u) - 1u) / 2u;
    var r: array<u32, 7>;
    for (var pos = 0u; pos < k; pos = pos + 1u) { r[pos] = mget(m + base + pos); }
    var v = 1u;
    for (var pos = 0u; pos < k; pos = pos + 1u) {
        v = (v << 1u) | rbitp(m + base + pos, r[pos]);
    }
    var s = i32(v);
    if neg == 1u { s = -s; }
    return s & 255;
}

// `sized` as a state machine with one bit call site (O_CMP), so the compiler inlines the
// coder once instead of four times. Same bits in the same order.
fn sizedc(m: u32) -> i32 {
    var stage = 0u;
    var k = 0u;
    var pos = 0u;
    var neg = 0u;
    var v = 1u;
    var base = 0u;
    loop {
        var idx = m;
        if stage == 1u { idx = m + 1u; } else if stage == 2u { idx = m + 2u + k; } else if stage == 3u { idx = m + base + pos; }
        let bit = rbit(idx);
        if stage == 0u {
            if bit == 1u { return 0; }
            stage = 1u;
        } else if stage == 1u {
            neg = bit;
            stage = 2u;
        } else if stage == 2u {
            if bit == 0u { stage = 3u; } else { k = k + 1u; if k >= 7u { stage = 3u; } }
            if stage == 3u {
                base = 9u + k * (max(k, 1u) - 1u) / 2u;
                if k == 0u { break; }
            }
        } else {
            v = (v << 1u) | bit;
            pos = pos + 1u;
            if pos >= k { break; }
        }
    }
    var s = i32(v);
    if neg == 1u { s = -s; }
    return s & 255;
}

// `sized` with the zero, sign and first unary probabilities already loaded, and each next
// unary or mantissa probability loaded before the current bit is decided. Every address is
// read once per call, before any store to it, so this is exact.
fn sizedp(m: u32, pz: u32, ps: u32, pu: u32) -> i32 {
    if rbitp(m, pz) == 1u { return 0; }
    let neg = rbitp(m + 1u, ps);
    var k = 0u;
    var pk = pu;
    loop {
        if k >= 7u { break; }
        var pn = 0u;
        if k < 6u { pn = mget(m + 3u + k); }
        if rbitp(m + 2u + k, pk) == 0u { break; }
        k = k + 1u;
        pk = pn;
    }
    let base = 9u + k * (max(k, 1u) - 1u) / 2u;
    var v = 1u;
    var pm = 0u;
    if k > 0u { pm = mget(m + base); }
    for (var pos = 0u; pos < k; pos = pos + 1u) {
        var pn = 0u;
        if pos + 1u < k { pn = mget(m + base + pos + 1u); }
        v = (v << 1u) | rbitp(m + base + pos, pm);
        pm = pn;
    }
    var s = i32(v);
    if neg == 1u { s = -s; }
    return s & 255;
}

// `Colours::code` with sized residuals and no bias.
fn colours(S: u32, cset: u32, pred: vec3<i32>, f: vec3<u32>) -> u32 {
    let m0 = S + SIZED + ((cset * 3u + 0u) * 16u + coarse(f.x)) * 37u;
    let m1 = S + SIZED + ((cset * 3u + 1u) * 16u + coarse(f.y)) * 37u;
    let m2 = S + SIZED + ((cset * 3u + 2u) * 16u + coarse(f.z)) * 37u;
    var o0 = 0;
    var o1 = 0;
    var o2 = 0;
    if O_BLOCK {
        o0 = sizedb(m0);
        o1 = sizedb(m1);
        o2 = sizedb(m2);
    } else if O_CMP {
        // One residual decoder in a loop the compiler cannot unroll (P.three = 3).
        for (var c = 0u; c < P.three; c = c + 1u) {
            var fc = f.x;
            if c == 1u { fc = f.y; } else if c == 2u { fc = f.z; }
            let o = sizedc(S + SIZED + ((cset * 3u + c) * 16u + coarse(fc)) * 37u);
            if c == 0u { o0 = o; } else if c == 1u { o1 = o; } else { o2 = o; }
        }
    } else if O_PRE {
        // The three channels' models are disjoint: issue their first loads together.
        let a0 = mget(m0); let a1 = mget(m0 + 1u); let a2 = mget(m0 + 2u);
        let b0 = mget(m1); let b1 = mget(m1 + 1u); let b2 = mget(m1 + 2u);
        let c0 = mget(m2); let c1 = mget(m2 + 1u); let c2 = mget(m2 + 2u);
        o0 = sizedp(m0, a0, a1, a2);
        o1 = sizedp(m1, b0, b1, b2);
        o2 = sizedp(m2, c0, c1, c2);
    } else {
        o0 = sized(m0);
        o1 = sized(m1);
        o2 = sized(m2);
    }
    let g = (pred.x + o0) & 255;
    let r = (g + pred.y + o1) & 255;
    let b = (g + pred.z + o2) & 255;
    return u32(r) | (u32(g) << 8u) | (u32(b) << 16u);
}

// Row values: one word per pixel (O_ROWS) as biased fields, 9 + 10 + 10 bits. Transformed
// pixels are (0..255, -255..255, -255..255) and changes (-255..255, -510..510, -510..510).
fn ld3(i: u32) -> vec3<i32> {
    if O_ROWS {
        let p = st[i];
        return vec3<i32>(i32(p & 511u) - 255, i32((p >> 9u) & 1023u) - 510, i32(p >> 19u) - 510);
    }
    return vec3<i32>(bitcast<i32>(st[i]), bitcast<i32>(st[i + 1u]), bitcast<i32>(st[i + 2u]));
}
fn st3(i: u32, v: vec3<i32>) {
    if O_ROWS {
        st[i] = u32(v.x + 255) | (u32(v.y + 510) << 9u) | (u32(v.z + 510) << 19u);
        return;
    }
    st[i] = bitcast<u32>(v.x);
    st[i + 1u] = bitcast<u32>(v.y);
    st[i + 2u] = bitcast<u32>(v.z);
}

fn key_frame(S: u32, F: u32, w: u32, h: u32) {
    for (var y = 0u; y < h; y = y + 1u) {
        for (var x = 0u; x < w; x = x + 1u) {
            let i = F + y * w + x;
            var a = vec3<i32>(0);
            if x > 0u { a = rct(fr[i - 1u]); } else if y > 0u { a = rct(fr[i - w]); }
            var b = a;
            if y > 0u { b = rct(fr[i - w]); }
            var c = b;
            if x > 0u && y > 0u { c = rct(fr[i - w - 1u]); }
            fr[i] = colours(S, 0u, med(a, b, c), fine(a, b, c));
        }
    }
}

fn block_frame(S: u32, F: u32, w: u32, h: u32) {
    let pixels = w * h;
    let per_row = (w + 15u) / 16u;
    let cols = (w + 7u) / 8u;
    let nblocks = per_row * ((h + 15u) / 16u);
    let ZEROS = LAST + nblocks;
    let COPIED = ZEROS + zwords(pixels);
    let ROW = COPIED + cols * ((h + 7u) / 8u);
    let ROWCOPY = ROW + per_row;
    let ROWS = ROWCOPY + 2u * cols;
    let bank = w * RS;
    for (var i = 0u; i < per_row; i = i + 1u) { st[S + ROW + i] = 1u; }
    for (var i = 0u; i < 2u * cols; i = i + 1u) { st[S + ROWCOPY + i] = 0u; }
    var left_zero = 1u;
    var flip = 0u;
    var index = 0u;
    // O_CARRY: the previous coded pixel's row values (both banks) and its upper neighbour.
    var have = false;
    var lt = 0u;
    var la_cur = vec3<i32>(0);
    var la_chg = vec3<i32>(0);
    var lb = vec3<i32>(0);
    var x = 0u;
    var y = 0u;
    loop {
        if index >= pixels { break; }
        if x == w { x = 0u; y = y + 1u; }
        if x == 0u { left_zero = 1u; flip = flip ^ 1u; have = false; }
        let cur = S + ROWS + flip * bank;
        let up = S + ROWS + (flip ^ 1u) * bank;
        let chg = S + ROWS + (2u + flip) * bank;
        let chg_up = S + ROWS + (3u - flip) * bank;
        let bx = x / 16u;
        if (y & 15u) == 0u && (x & 15u) == 0u {
            var all = true;
            var two = 2u;
            if O_CMP { two = P.two; }
            for (var sy = 0u; sy < two; sy = sy + 1u) {
                for (var sx = 0u; sx < two; sx = sx + 1u) {
                    let cx = x + sx * 8u;
                    let cy = y + sy * 8u;
                    if cx >= w || cy >= h { continue; }
                    let r = (cy / 8u) * cols + cx / 8u;
                    let mine = st[S + COPIED + r];
                    var left = mine;
                    if cx > 0u { left = st[S + COPIED + r - 1u]; }
                    let c = rbit(S + COPYP + mine * 2u + left);
                    st[S + COPIED + r] = c;
                    st[S + ROWCOPY + sy * cols + cx / 8u] = c;
                    all = all && c == 1u;
                }
            }
            if !all {
                let bi = (y / 16u) * per_row + bx;
                let mine = st[S + LAST + bi];
                var left = mine;
                if bx > 0u { left = st[S + LAST + bi - 1u]; }
                let t = rbit(S + CHOICE + mine * 2u + left);
                st[S + ROW + bx] = t;
                st[S + LAST + bi] = t;
            }
        }
        let copy_row = ((y & 15u) >> 3u) * cols;
        if st[S + ROWCOPY + copy_row + (x >> 3u)] == 1u {
            var limit = w;
            if (y & 15u) == 0u { limit = min((bx + 1u) * 16u, w); }
            var stop = (x | 7u) + 1u;
            loop {
                if stop >= limit { break; }
                if st[S + ROWCOPY + copy_row + (stop >> 3u)] != 1u { break; }
                stop = stop + 8u;
            }
            let end_x = min(stop, w);
            var xx = x;
            if O_BATCH {
                // Issue four frame loads before any store, so their latencies overlap.
                loop {
                    if xx + 4u > end_x { break; }
                    let q = F + y * w + xx;
                    let p0 = fr[q];
                    let p1 = fr[q + 1u];
                    let p2 = fr[q + 2u];
                    let p3 = fr[q + 3u];
                    st3(cur + xx * RS, rct(p0));
                    st3(cur + (xx + 1u) * RS, rct(p1));
                    st3(cur + (xx + 2u) * RS, rct(p2));
                    st3(cur + (xx + 3u) * RS, rct(p3));
                    for (var k = 0u; k < 4u; k = k + 1u) {
                        st3(chg + (xx + k) * RS, vec3<i32>(0));
                        zset(S + ZEROS, y * w + xx + k, 1u);
                    }
                    xx = xx + 4u;
                }
            }
            for (; xx < end_x; xx = xx + 1u) {
                st3(cur + xx * RS, rct(fr[F + y * w + xx]));
                st3(chg + xx * RS, vec3<i32>(0));
                zset(S + ZEROS, y * w + xx, 1u);
            }
            have = false;
            if COUNT { ncopied = ncopied + (end_x - x); }
            left_zero = 1u;
            index = index + (end_x - x);
            x = end_x;
            continue;
        }
        let temporal = st[S + ROW + bx];
        let then = rct(fr[F + index]);
        var rc = cur;
        var ru = up;
        var base = vec3<i32>(0);
        if temporal == 1u { rc = chg; ru = chg_up; base = then; }
        var a = vec3<i32>(0);
        var b = vec3<i32>(0);
        var c = vec3<i32>(0);
        if x > 0u && y > 0u {
            b = ld3(ru + x * RS);
            if O_CARRY && have {
                if temporal == 1u { a = la_chg; } else { a = la_cur; }
                if lt == temporal { c = lb; } else { c = ld3(ru + (x - 1u) * RS); }
            } else {
                a = ld3(rc + (x - 1u) * RS);
                c = ld3(ru + (x - 1u) * RS);
            }
        } else if y > 0u {
            a = ld3(ru + x * RS); b = a; c = a;
        } else if x > 0u {
            a = ld3(rc + (x - 1u) * RS); b = a; c = a;
        }
        let pred = base + med(a, b, c);
        let f = fine(a, b, c);
        var upz = 1u;
        if index >= w { upz = zget(S + ZEROS, index - w); }
        let ctx = ((((f.x * 2u + temporal) * 2u + left_zero) * 2u + upz) * 2u) + zget(S + ZEROS, index);
        let z = rbit(S + ZERO + ctx);
        left_zero = z;
        zset(S + ZEROS, index, z);
        if COUNT { if z == 1u { nzero = nzero + 1u; } else { ncoded = ncoded + 1u; } }
        var coded = 0u;
        if z == 1u {
            let g = pred.x & 255;
            coded = u32((g + pred.y) & 255) | (u32(g) << 8u) | (u32((g + pred.z) & 255) << 16u);
        } else {
            coded = colours(S, temporal, pred, f);
        }
        fr[F + index] = coded;
        let now = rct(coded);
        st3(chg + x * RS, now - then);
        st3(cur + x * RS, now);
        if O_CARRY {
            // Valid as the next pixel's left and upper-left only when this pixel's b came
            // from the row above (y > 0); row starts and copy spans clear it.
            have = y > 0u;
            lt = temporal;
            la_cur = now;
            la_chg = now - then;
            lb = b;
        }
        index = index + 1u;
        x = x + 1u;
    }
}

fn reset_blocks(S: u32, w: u32, h: u32) {
    let pixels = w * h;
    let per_row = (w + 15u) / 16u;
    let cols = (w + 7u) / 8u;
    let nblocks = per_row * ((h + 15u) / 16u);
    for (var i = 0u; i < 4u; i = i + 1u) { mset(S + CHOICE + i, HALF); mset(S + COPYP + i, HALF); }
    for (var i = 0u; i < 256u; i = i + 1u) { mset(S + ZERO + i, HALF); }
    for (var i = 0u; i < nblocks; i = i + 1u) { st[S + LAST + i] = 1u; }
    var ones = 1u;
    if PACK { ones = 0xFFFFFFFFu; }
    for (var i = 0u; i < zwords(pixels); i = i + 1u) { st[S + LAST + nblocks + i] = ones; }
    let copied = LAST + nblocks + zwords(pixels);
    for (var i = 0u; i < cols * ((h + 7u) / 8u); i = i + 1u) { st[S + copied + i] = 0u; }
}

@compute @workgroup_size(WORKGROUP)
fn decode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let li = gid.x;
    if li >= P.lanes { return; }
    let L = lanes[li];
    boff = L.byte_off;
    blen = L.byte_len;
    let R = li * 4u;
    let S = L.state_off;
    sbase = S;
    widx = 0xFFFFFFFFu;
    if MWG && P.f0 != 0u {
        for (var i = 0u; i < LAST; i = i + 1u) { mdl[i] = st[S + i]; }
    }
    if P.f0 == 0u {
        err = 0u;
        range = 0xFFFFFFFFu;
        code = 0u;
        at = 0u;
        if next_byte() != 0u { err = err | 2u; }
        for (var i = 0u; i < 4u; i = i + 1u) { code = (code << 8u) | next_byte(); }
        for (var i = 0u; i < 3552u; i = i + 1u) { mset(S + SIZED + i, HALF); }
    } else {
        code = regs[R];
        range = regs[R + 1u];
        at = regs[R + 2u];
        err = regs[R + 3u];
    }
    let f1 = min(P.f1, L.frames);
    for (var f = P.f0; f < f1; f = f + 1u) {
        if COUNT { nbits = 0u; ncoded = 0u; nzero = 0u; ncopied = 0u; }
        if f == 0u {
            key_frame(S, L.frame_off, L.width, L.height);
            if COUNT { ncoded = L.width * L.height; }
        } else {
            if f == 1u { reset_blocks(S, L.width, L.height); }
            block_frame(S, L.frame_off, L.width, L.height);
        }
        if P.hash != 0u {
            var hsh = 2166136261u;
            for (var i = 0u; i < L.width * L.height; i = i + 1u) { hsh = (hsh ^ fr[L.frame_off + i]) * 16777619u; }
            hashes[L.hash_off + f] = hsh;
        }
        if COUNT {
            let c = P.count_base + (L.hash_off + f) * 5u;
            hashes[c] = nbits;
            hashes[c + 1u] = ncoded;
            hashes[c + 2u] = nzero;
            hashes[c + 3u] = ncopied;
            hashes[c + 4u] = at;
        }
    }
    if f1 == L.frames && P.f0 < L.frames && at != blen { err = err | 4u; }
    if MWG {
        for (var i = 0u; i < LAST; i = i + 1u) { st[S + i] = mdl[i]; }
    }
    regs[R] = code;
    regs[R + 1u] = range;
    regs[R + 2u] = at;
    regs[R + 3u] = err;
}
"#;

/// State words per lane, as the kernel lays them out.
fn state_words(w: u32, h: u32, pack: bool, rows: bool) -> u32 {
    let (per_row, cols) = (w.div_ceil(16), w.div_ceil(8));
    let zeros = if pack { (w * h).div_ceil(32) } else { w * h };
    let stride = if rows { 1 } else { 3 };
    3816 + per_row * h.div_ceil(16)
        + zeros
        + cols * h.div_ceil(8)
        + per_row
        + 2 * cols
        + 4 * w * stride
}

fn pack(rgb: [u8; 3]) -> u32 {
    u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16)
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A segment: first frame, end frame, payload byte range.
type Segments = Vec<(u32, u32, usize, usize)>;

/// The coded segments of one brick, with its width, height and mode.
fn segments(bytes: &[u8]) -> Result<(u32, u32, u8, Segments), String> {
    if bytes.len() < 45 || &bytes[..4] != b"VVF0" {
        return Err("not a coded brick".into());
    }
    let (w, h, frames, mode) = (
        u32_at(bytes, 8),
        u32_at(bytes, 12),
        u32_at(bytes, 24),
        bytes[32],
    );
    let payload = (41usize, bytes.len() - 4);
    if mode == 11 {
        return Ok((w, h, mode, vec![(0, frames, payload.0, payload.1)]));
    }
    if mode != 12 {
        return Err(format!("mode {mode}"));
    }
    let p = &bytes[payload.0..payload.1];
    let trailer = p.len() - 8;
    let keys = u32_at(p, trailer) as usize;
    let index = trailer - keys * 16;
    let mut out: Vec<(u32, u32, usize, usize)> = Vec::new();
    let mut offset = 0usize;
    for k in 0..keys {
        let e = index + k * 16;
        let first = u32_at(p, e);
        let length = u64::from_le_bytes(p[e + 4..e + 12].try_into().map_err(|_| "index")?) as usize;
        if let Some(last) = out.last_mut() {
            last.1 = first;
        }
        out.push((
            first,
            frames,
            payload.0 + offset,
            payload.0 + offset + length,
        ));
        offset += length;
    }
    Ok((w, h, mode, out))
}

struct Options {
    path: String,
    window: Option<u32>,
    lanes: usize,
    batch: u32,
    workgroup: u32,
    repeats: u32,
    cpu: bool,
    log: Option<String>,
    gate: Option<String>,
    select: Option<Vec<usize>>,
    costs: Option<String>,
    pack: bool,
    pad_kib: u32,
    models_wg: bool,
    opt: Vec<String>,
}

/// `I`, `IxN` and `A-B`, comma-separated.
fn parse_select(spec: &str) -> Result<Vec<usize>, String> {
    let mut out = Vec::new();
    for item in spec.split(',').filter(|i| !i.is_empty()) {
        let bad = |_| format!("bad --select item {item}");
        if let Some((i, n)) = item.split_once('x') {
            let (i, n): (usize, usize) = (i.parse().map_err(bad)?, n.parse().map_err(bad)?);
            out.extend(std::iter::repeat_n(i, n));
        } else if let Some((a, b)) = item.split_once('-') {
            let (a, b): (usize, usize) = (a.parse().map_err(bad)?, b.parse().map_err(bad)?);
            out.extend(a..=b);
        } else {
            out.push(item.parse().map_err(bad)?);
        }
    }
    Ok(out)
}

fn parse() -> Result<Options, String> {
    let mut o = Options {
        path: String::new(),
        window: Some(0),
        lanes: usize::MAX,
        batch: 1,
        workgroup: 1,
        repeats: 3,
        cpu: false,
        log: None,
        gate: None,
        select: None,
        costs: None,
        pack: false,
        pad_kib: 0,
        models_wg: false,
        opt: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--window" => o.window = Some(value()?.parse().map_err(|e| format!("{e}"))?),
            "--all" => o.window = None,
            "--lanes" => o.lanes = value()?.parse().map_err(|e| format!("{e}"))?,
            "--batch" => o.batch = value()?.parse().map_err(|e| format!("{e}"))?,
            "--workgroup" => o.workgroup = value()?.parse().map_err(|e| format!("{e}"))?,
            "--repeats" => o.repeats = value()?.parse().map_err(|e| format!("{e}"))?,
            "--cpu" => o.cpu = true,
            "--log" => o.log = Some(value()?),
            "--gate" => o.gate = Some(value()?),
            "--select" => o.select = Some(parse_select(&value()?)?),
            "--select-file" => {
                o.select = Some(parse_select(
                    &std::fs::read_to_string(value()?)
                        .map_err(|e| format!("{e}"))?
                        .replace(['\n', ' '], ","),
                )?)
            }
            "--costs" => o.costs = Some(value()?),
            "--pack-zeros" => o.pack = true,
            "--models-wg" => o.models_wg = true,
            "--opt" => {
                o.opt = value()?
                    .split(',')
                    .filter(|x| !x.is_empty())
                    .map(String::from)
                    .collect();
                if let Some(bad) = o.opt.iter().find(|x| {
                    !matches!(
                        x.as_str(),
                        "pre"
                            | "sel"
                            | "norm"
                            | "word"
                            | "mul"
                            | "compact"
                            | "guard"
                            | "rows"
                            | "batch"
                            | "carry"
                            | "block"
                    )
                }) {
                    return Err(format!("--opt: unknown {bad} (pre, sel, norm, word, mul, compact, guard, rows, batch, carry, block)"));
                }
            }
            "--state-pad" => o.pad_kib = value()?.parse().map_err(|e| format!("{e}"))?,
            _ if o.path.is_empty() && !a.starts_with("--") => o.path = a,
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    if o.path.is_empty()
        || o.batch == 0
        || (o.models_wg && o.workgroup != 1)
        || !matches!(o.workgroup, 1 | 2 | 4 | 8 | 16 | 32 | 64)
    {
        return Err("usage: brick_gpu FILE.vvf [--window W | --all] [--lanes N] [--batch F] [--workgroup G] [--repeats R] [--cpu] [--log FILE] [--gate FILE] [--select SPEC | --select-file FILE] [--costs FILE] [--pack-zeros] [--models-wg] [--opt pre,sel,norm,word,mul,compact,guard,rows,batch,carry,block] [--state-pad KIB]".into());
    }
    Ok(o)
}

#[derive(Clone)]
struct LaneInfo {
    brick: usize,
    first: u32,
    frames: u32,
    w: u32,
    h: u32,
    byte_off: u32,
    byte_len: u32,
    /// This segment's share of its brick's single-thread CPU decode time.
    cpu_seconds: f64,
    hashes: Vec<u32>,
    last: Vec<u32>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let o = parse()?;
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file = TiledFile::open(BufReader::new(File::open(&o.path)?), &limits)?;
    let plan = file.plan();

    // Collect the samples bricks' segments; decode each brick on the CPU for reference.
    let mut infos: Vec<LaneInfo> = Vec::new();
    let mut stream: Vec<u8> = Vec::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let (mut cpu_seconds, mut cpu_pixels) = (0f64, 0f64);
    'windows: for window in 0..plan.window_count() {
        if o.window.is_some_and(|w| w != window) {
            continue;
        }
        for tile in 0..plan.tile_count() {
            if infos.len() >= o.lanes {
                break 'windows;
            }
            let brick = window as usize * plan.tile_count() + tile;
            let bytes = file.brick_bytes(brick, &limits)?;
            let (w, h, _mode, segs) = match segments(&bytes) {
                Ok(s) => s,
                Err(e) => {
                    *skipped
                        .entry(format!("{} ({e})", coded_mode(&bytes).unwrap_or("native")))
                        .or_default() += 1;
                    continue;
                }
            };
            // CPU reference: the real decoder, every frame of the brick.
            let frames = segs.last().map_or(0, |s| s.1);
            let mut brick_frames: Vec<Vec<u32>> = Vec::with_capacity(frames as usize);
            let t = Instant::now();
            decode_samples_range(&bytes, 0, frames, &limits, |_, f| {
                brick_frames.push(f.iter().map(|&p| pack(p)).collect());
                Ok(())
            })?;
            let brick_seconds = t.elapsed().as_secs_f64();
            if o.cpu {
                cpu_seconds += brick_seconds;
                cpu_pixels += f64::from(w * h) * f64::from(frames);
            }
            let hashes: Vec<u32> = brick_frames
                .iter()
                .map(|f| {
                    f.iter()
                        .fold(2_166_136_261u32, |h, &p| (h ^ p).wrapping_mul(16_777_619))
                })
                .collect();
            for &(first, end, from, to) in &segs {
                while !stream.len().is_multiple_of(4) {
                    stream.push(0);
                }
                let byte_off = stream.len() as u32;
                stream.extend_from_slice(&bytes[from..to]);
                infos.push(LaneInfo {
                    brick,
                    first,
                    frames: end - first,
                    w,
                    h,
                    byte_off,
                    byte_len: (to - from) as u32,
                    cpu_seconds: brick_seconds * f64::from(end - first) / f64::from(frames.max(1)),
                    hashes: hashes[first as usize..end as usize].to_vec(),
                    last: brick_frames[end as usize - 1].clone(),
                });
            }
        }
    }
    while !stream.len().is_multiple_of(4) {
        stream.push(0);
    }
    let collected = infos.len();
    if let Some(sel) = &o.select {
        infos = sel
            .iter()
            .map(|&i| {
                infos
                    .get(i)
                    .cloned()
                    .ok_or(format!("--select: lane {i} of {collected}"))
            })
            .collect::<Result<_, _>>()?;
    }
    // Lay out each selected lane's state, frame and hash slots.
    let mut lane_words: Vec<[u32; 8]> = Vec::new();
    let mut expected_hashes: Vec<u32> = Vec::new();
    let (mut state_total, mut frame_total, mut hash_total) = (0u32, 0u32, 0u32);
    for l in &infos {
        lane_words.push([
            l.byte_off,
            l.byte_len,
            l.w,
            l.h,
            l.frames,
            state_total,
            frame_total,
            hash_total,
        ]);
        expected_hashes.extend_from_slice(&l.hashes);
        state_total +=
            state_words(l.w, l.h, o.pack, o.opt.iter().any(|x| x == "rows")) + o.pad_kib * 256;
        frame_total += l.w * l.h;
        hash_total += l.frames;
    }
    let lanes = infos.len() as u32;
    if lanes == 0 {
        return Err("no golomb8 samples bricks in the selection".into());
    }
    let max_frames = infos.iter().map(|l| l.frames).max().unwrap_or(0);
    let lane_pixels: Vec<f64> = infos
        .iter()
        .map(|l| f64::from(l.w * l.h) * f64::from(l.frames))
        .collect();
    let total_pixels: f64 = lane_pixels.iter().sum();
    let tile = (infos[0].w, infos[0].h);
    println!(
        "file={} lanes={} of {collected} bricks={} tile={}x{} max_frames={} pixels={:.0} coded_bytes={} skipped={:?} pack_zeros={} state_pad_kib={} state_kib_per_lane={:.1}",
        o.path,
        lanes,
        infos.iter().map(|l| l.brick).collect::<std::collections::BTreeSet<_>>().len(),
        tile.0,
        tile.1,
        max_frames,
        total_pixels,
        stream.len(),
        skipped,
        o.pack,
        o.pad_kib,
        f64::from(state_total) * 4.0 / 1024.0 / f64::from(lanes)
    );
    if o.cpu {
        println!(
            "cpu_reference decode_samples_range one thread: seconds={:.3} ns_per_pixel={:.2} pixels_per_second={:.0}",
            cpu_seconds,
            cpu_seconds * 1e9 / cpu_pixels,
            cpu_pixels / cpu_seconds
        );
    }

    // Device and buffers.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or("no Vulkan adapter")?;
    let al = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("brick-gpu"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: al.max_storage_buffer_binding_size,
                max_buffer_size: al.max_buffer_size,
                max_storage_buffers_per_shader_stage: 6,
                max_compute_workgroup_storage_size: al.max_compute_workgroup_storage_size,
                ..wgpu::Limits::downlevel_defaults()
            },
        },
        None,
    ))?;
    let device_bytes = u64::from(state_total) * 4
        + u64::from(frame_total) * 4
        + stream.len() as u64
        + u64::from(hash_total) * 4;
    eprintln!(
        "adapter: {}; device buffers {:.1} MiB (state {:.1}, frames {:.1}, coded {:.1})",
        adapter.get_info().name,
        device_bytes as f64 / 1048576.0,
        f64::from(state_total) * 4.0 / 1048576.0,
        f64::from(frame_total) * 4.0 / 1048576.0,
        stream.len() as f64 / 1048576.0
    );
    let build = |counting: bool| -> Result<wgpu::ComputePipeline, String> {
        let source = SHADER
            .replace("WORKGROUP", &o.workgroup.to_string())
            .replace("COUNTING", if counting { "true" } else { "false" })
            .replace("PACKING", if o.pack { "true" } else { "false" })
            .replace("MODELSWG", if o.models_wg { "true" } else { "false" })
            .replace("MDLWORDS", if o.models_wg { "3816" } else { "1" })
            .replace(
                "OPTPRE",
                if o.opt.iter().any(|x| x == "pre") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTSEL",
                if o.opt.iter().any(|x| x == "sel") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTNORM",
                if o.opt.iter().any(|x| x == "norm") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTWORD",
                if o.opt.iter().any(|x| x == "word") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTMUL",
                if o.opt.iter().any(|x| x == "mul") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTCMP",
                if o.opt.iter().any(|x| x == "compact") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTGUARD",
                if o.opt.iter().any(|x| x == "guard") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTROWS",
                if o.opt.iter().any(|x| x == "rows") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "ROWSTRIDE",
                if o.opt.iter().any(|x| x == "rows") {
                    "1u"
                } else {
                    "3u"
                },
            )
            .replace(
                "OPTBATCH",
                if o.opt.iter().any(|x| x == "batch") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTCARRY",
                if o.opt.iter().any(|x| x == "carry") {
                    "true"
                } else {
                    "false"
                },
            )
            .replace(
                "OPTBLOCK",
                if o.opt.iter().any(|x| x == "block") {
                    "true"
                } else {
                    "false"
                },
            );
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brick"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("brick"),
            layout: None,
            module: &module,
            entry_point: "decode",
        });
        if let Some(e) = pollster::block_on(device.pop_error_scope()) {
            return Err(format!("shader: {e}"));
        }
        Ok(pipeline)
    };
    let pipeline = build(false)?;
    let words = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let init = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let storage =
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
    let lane_buf = init(
        "lanes",
        &words(&lane_words.concat()),
        wgpu::BufferUsages::STORAGE,
    );
    let byte_buf = init("bytes", &stream, wgpu::BufferUsages::STORAGE);
    let empty = |label: &str, n: u32| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: u64::from(n.max(1)) * 4,
            usage: storage,
            mapped_at_creation: false,
        })
    };
    let st_buf = empty("state", state_total);
    let fr_buf = empty("frames", frame_total);
    let reg_buf = empty("regs", lanes * 4);
    // Frame hashes, then (counting pass) 5 counters per lane frame.
    let hash_buf = empty("hashes", hash_total * 6);
    let params = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("params"),
        size: 32,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind_for = |pipeline: &wgpu::ComputePipeline| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brick"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lane_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: byte_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: st_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: fr_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: reg_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: hash_buf.as_entire_binding(),
                },
            ],
        })
    };
    let bind = bind_for(&pipeline);
    let log = std::sync::Mutex::new(match &o.log {
        Some(path) => Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?,
        ),
        None => None,
    });
    let frames_of: Vec<u32> = infos.iter().map(|l| l.frames).collect();
    let area_of: Vec<u32> = infos.iter().map(|l| l.w * l.h).collect();
    // One whole decode: dispatches of `batch` frames until every lane is done.
    // Returns per-dispatch wall times.
    let run = |pipeline: &wgpu::ComputePipeline,
               bind: &wgpu::BindGroup,
               batch: u32,
               hash: bool|
     -> Vec<f64> {
        let mut times = Vec::new();
        let mut f0 = 0;
        while f0 < max_frames {
            let f1 = (f0 + batch).min(max_frames);
            if let (false, Some(gate)) = (hash, &o.gate) {
                while !std::path::Path::new(gate).exists() {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            queue.write_buffer(
                &params,
                0,
                &words(&[lanes, f0, f1, u32::from(hash), hash_total, 3, 2, 0]),
            );
            let t = Instant::now();
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: None,
                    timestamp_writes: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(lanes.div_ceil(o.workgroup), 1, 1);
            }
            queue.submit(Some(encoder.finish()));
            device.poll(wgpu::Maintain::Wait);
            times.push(t.elapsed().as_secs_f64());
            if !hash {
                if let Ok(mut guard) = log.lock() {
                    if let Some(file) = guard.as_mut() {
                        use std::io::Write;
                        let pixels: u64 = frames_of
                            .iter()
                            .zip(&area_of)
                            .map(|(&n, &a)| u64::from(a) * u64::from(n.min(f1).saturating_sub(f0)))
                            .sum();
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0.0, |d| d.as_secs_f64());
                        let _ = writeln!(file, "{now:.6} {pixels}");
                    }
                }
            }
            f0 = f1;
        }
        times
    };
    let read = |buffer: &wgpu::Buffer, n: u32| -> Result<Vec<u32>, Box<dyn std::error::Error>> {
        let size = u64::from(n) * 4;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
        queue.submit(Some(encoder.finish()));
        let (sender, receiver) = mpsc::channel();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = sender.send(r);
        });
        device.poll(wgpu::Maintain::Wait);
        receiver.recv_timeout(Duration::from_secs(120))??;
        let v = staging
            .slice(..)
            .get_mapped_range()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        staging.unmap();
        Ok(v)
    };

    // 1. Exactness, with hashing on, in the timed batch size.
    let t = Instant::now();
    run(&pipeline, &bind, o.batch, true);
    let verify_seconds = t.elapsed().as_secs_f64();
    let hashes = read(&hash_buf, hash_total)?;
    let regs = read(&reg_buf, lanes * 4)?;
    let frames = read(&fr_buf, frame_total)?;
    let wrong_hashes = hashes
        .iter()
        .zip(&expected_hashes)
        .filter(|(a, b)| a != b)
        .count();
    let errors = regs.chunks(4).filter(|r| r[3] != 0).count();
    let mut wrong_last = 0usize;
    let mut at = 0usize;
    for (i, info) in infos.iter().enumerate() {
        let n = (info.w * info.h) as usize;
        wrong_last += frames[at..at + n]
            .iter()
            .zip(&infos[i].last)
            .filter(|(a, b)| a != b)
            .count();
        at += n;
    }
    println!(
        "exactness: frame_hashes_wrong={wrong_hashes}/{} last_frame_pixels_wrong={wrong_last} lanes_with_coder_errors={errors} (verify pass {verify_seconds:.3} s, hashing on)",
        hashes.len()
    );
    if wrong_hashes != 0 || wrong_last != 0 || errors != 0 {
        for (i, info) in infos.iter().enumerate().take(4) {
            let first_bad = (0..info.frames).find(|&f| {
                let k = (lane_words[i][7] + f) as usize;
                hashes[k] != expected_hashes[k]
            });
            eprintln!(
                "lane {i} brick {} first {} frames {}: regs {:?} first wrong frame {:?}",
                info.brick,
                info.first,
                info.frames,
                &regs[i * 4..i * 4 + 4],
                first_bad
            );
        }
        return Err("GPU decode differs from decode_samples_range".into());
    }

    // 1b. Work counters: one more exact pass with the counting kernel.
    if let Some(path) = &o.costs {
        let counting = build(true)?;
        let bind = bind_for(&counting);
        run(&counting, &bind, o.batch, true);
        let counted = read(&hash_buf, hash_total * 6)?;
        let wrong = counted[..hash_total as usize]
            .iter()
            .zip(&expected_hashes)
            .filter(|(a, b)| a != b)
            .count();
        if wrong != 0 {
            return Err(format!("counting pass: {wrong} frame hashes differ").into());
        }
        use std::io::Write;
        let mut out = std::io::BufWriter::new(File::create(path)?);
        writeln!(out, "# L lane brick first frames byte_len cpu_seconds")?;
        writeln!(
            out,
            "# F lane frame bits coded_px zero_px copied_px byte_pos"
        )?;
        for (i, l) in infos.iter().enumerate() {
            let sel = o.select.as_ref().map_or(i, |s| s[i]);
            writeln!(
                out,
                "L {sel} {} {} {} {} {:.6}",
                l.brick, l.first, l.frames, l.byte_len, l.cpu_seconds
            )?;
            for f in 0..l.frames {
                let c = (hash_total + (lane_words[i][7] + f) * 5) as usize;
                writeln!(
                    out,
                    "F {sel} {f} {} {} {} {} {}",
                    counted[c],
                    counted[c + 1],
                    counted[c + 2],
                    counted[c + 3],
                    counted[c + 4]
                )?;
            }
        }
        println!("costs: {path} (counting pass exact)");
    }

    // 2. Timed decodes, hashing off.
    let mut walls = Vec::new();
    let mut dispatch_times = Vec::new();
    for _ in 0..o.repeats {
        let t = Instant::now();
        dispatch_times = run(&pipeline, &bind, o.batch, false);
        walls.push(t.elapsed().as_secs_f64());
    }
    walls.sort_by(f64::total_cmp);
    let wall = walls[walls.len() / 2];
    dispatch_times.sort_by(f64::total_cmp);
    // The longest lane sets the wall time.
    let per_lane_pixels = lane_pixels.iter().copied().fold(0.0, f64::max);
    println!(
        "gpu opt={} lanes={lanes} batch={} workgroup={} wall_s={:.3} (min {:.3}, max {:.3}) pixels_per_second={:.0} uhd_frame_equivalents_per_s={:.3} us_per_pixel_per_lane={:.3} lane_frames_per_s={:.2} dispatch_median_ms={:.2} dispatch_max_ms={:.2}",
        if o.opt.is_empty() { "none".to_string() } else { o.opt.join(",") },
        o.batch,
        o.workgroup,
        wall,
        walls[0],
        walls[walls.len() - 1],
        total_pixels / wall,
        total_pixels / wall / (3840.0 * 2160.0),
        wall * 1e6 / per_lane_pixels,
        f64::from(max_frames) / wall,
        dispatch_times[dispatch_times.len() / 2] * 1e3,
        dispatch_times[dispatch_times.len() - 1] * 1e3
    );
    Ok(())
}
