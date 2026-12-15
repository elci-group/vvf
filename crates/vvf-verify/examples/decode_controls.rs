// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Same-time decoder-control experiments. No codec or default-path changes.
//! decode_controls FILE TICK OUTPUT_DIR [ROUNDS=3] [FOCUS_X FOCUS_Y]
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};
use vvf_container::tiled::TiledFile;
use vvf_core::{
    tiled::{BrickJob, BrickSource, Expanded, FrameSink, TilePlan, TileRect},
    Error, Limits, Rgb, Scene,
};
use vvf_decoder::tiled::TiledDecoder;
use vvf_verify::sha256::{hex, Sha256};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn cpu() -> Option<u64> {
    fs::read_to_string("/proc/self/stat").ok().and_then(|s| {
        let fields: Vec<_> = s.rsplit_once(") ")?.1.split_whitespace().collect();
        Some(
            (fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
                * 10_000_000,
        )
    })
}
fn elapsed_cpu(before: Option<u64>) -> String {
    before
        .zip(cpu())
        .map(|(a, b)| b.saturating_sub(a).to_string())
        .unwrap_or_default()
}
fn thread_cpu() -> Option<u64> {
    fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

struct CountRead {
    file: File,
    bytes: Arc<AtomicU64>,
}
impl Read for CountRead {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(b)?;
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}
impl Seek for CountRead {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(p)
    }
}

#[derive(Clone, Copy, Debug)]
enum Coverage {
    Exact,
    Stripes(usize),
    Roi(u32),
}
impl Coverage {
    fn name(self) -> String {
        match self {
            Self::Exact => "exact".into(),
            Self::Stripes(s) => format!("stripes{s}"),
            Self::Roi(s) => format!("roi_side_{s}"),
        }
    }
    fn roi(self, plan: TilePlan) -> TileRect {
        let factor = match self {
            Self::Roi(f) => f,
            _ => 1,
        };
        let (width, height) = (plan.width / factor, plan.height / factor);
        TileRect {
            x: (plan.width - width) / 2,
            y: (plan.height - height) / 2,
            width,
            height,
        }
    }
    fn keep(self, plan: TilePlan, tile: usize) -> bool {
        match self {
            Self::Exact => true,
            Self::Stripes(s) => {
                tile % plan.columns() as usize % s == 0
                    || tile % plan.columns() as usize == plan.columns() as usize - 1
            }
            Self::Roi(_) => {
                let a = plan.tile(tile);
                let b = self.roi(plan);
                a.x < b.x + b.width
                    && b.x < a.x + a.width
                    && a.y < b.y + b.height
                    && b.y < a.y + a.height
            }
        }
    }
}

struct MaskSource {
    source: TiledFile<BufReader<CountRead>>,
    policy: Coverage,
}
impl BrickSource for MaskSource {
    fn plan(&self) -> TilePlan {
        self.source.plan()
    }
    fn timebase(&self) -> (u32, u32) {
        self.source.timebase()
    }
    fn load_brick(&mut self, b: usize, l: &Limits) -> std::result::Result<Scene, Error> {
        if !self.policy.keep(self.plan(), b % self.plan().tile_count()) {
            return Err(Error::Unsupported("masked brick must stream"));
        }
        self.source.load_brick(b, l)
    }
    fn brick_cost(&self, b: usize) -> Option<u64> {
        if self.policy.keep(self.plan(), b % self.plan().tile_count()) {
            self.source.brick_cost(b)
        } else {
            Some(0)
        }
    }
    fn stream_brick(
        &mut self,
        b: usize,
        from: u32,
        to: u32,
        l: &Limits,
        emit: &mut FrameSink<'_>,
    ) -> Option<std::result::Result<(), Error>> {
        if self.policy.keep(self.plan(), b % self.plan().tile_count()) {
            return self.source.stream_brick(b, from, to, l, emit);
        }
        let pixels = self.plan().tile(b % self.plan().tile_count()).pixels();
        Some((|| {
            let frame = vec![[0; 3]; pixels];
            for tick in from..to {
                emit(tick, &frame)?;
            }
            Ok(())
        })())
    }
    fn fetch_brick(
        &mut self,
        b: usize,
        l: &Limits,
    ) -> Option<std::result::Result<BrickJob, Error>> {
        if self.policy.keep(self.plan(), b % self.plan().tile_count()) {
            return self.source.fetch_brick(b, l);
        }
        let pixels = self.plan().tile(b % self.plan().tile_count()).pixels();
        Some(Ok(Box::new(move |from, to, limits, emit| {
            if pixels
                .checked_mul(3)
                .map_or(true, |n| n > limits.max_output_bytes)
            {
                return Err(Error::Limit("masked frame"));
            }
            let frame = vec![[0; 3]; pixels];
            for tick in from..to {
                emit(tick, &frame)?;
            }
            Ok(Expanded::Streamed)
        })))
    }
}

fn interpolate_stripes(frame: &mut [Rgb], plan: TilePlan, stride: usize) {
    let w = plan.width as usize;
    let known: Vec<_> = (0..w)
        .map(|x| {
            (x / plan.tile_width as usize) % stride == 0
                || x / plan.tile_width as usize == plan.columns() as usize - 1
        })
        .collect();
    let mut x = 0;
    while x < w {
        if known[x] {
            x += 1;
            continue;
        }
        let start = x;
        while x < w && !known[x] {
            x += 1;
        }
        let (left, right) = (start - 1, x); // first and last tile columns are always exact
        let span = (right - left) as u32;
        for row in frame.chunks_exact_mut(w) {
            let (a, b) = (row[left], row[right]);
            for (offset, pixel) in row.iter_mut().enumerate().take(right).skip(start) {
                let distance = (offset - left) as u32;
                *pixel = std::array::from_fn(|c| {
                    ((u32::from(a[c]) * (span - distance) + u32::from(b[c]) * distance + span / 2)
                        / span) as u8
                });
            }
        }
    }
}

fn crop(frame: &[Rgb], width: usize, rect: TileRect) -> Vec<Rgb> {
    let mut out = Vec::with_capacity(rect.pixels());
    for y in rect.y..rect.y + rect.height {
        let first = y as usize * width + rect.x as usize;
        out.extend_from_slice(&frame[first..first + rect.width as usize]);
    }
    out
}

struct SourceResult {
    pixels: Vec<Rgb>,
    width: usize,
    height: usize,
    read: u64,
    payload: u64,
    tiles: usize,
    decode_ns: u128,
    decode_cpu: String,
    render_ns: u128,
    render_cpu: String,
    roi: TileRect,
}
fn source_trial(path: &str, tick: u32, policy: Coverage, limits: Limits) -> Result<SourceResult> {
    let bytes = Arc::new(AtomicU64::new(0));
    let before = cpu();
    let started = Instant::now();
    let source = TiledFile::open(
        BufReader::new(CountRead {
            file: File::open(path)?,
            bytes: bytes.clone(),
        }),
        &limits,
    )?;
    let plan = source.plan();
    let window = tick / plan.window_frames;
    let mut payload = 0;
    let mut tiles = 0;
    for tile in 0..plan.tile_count() {
        if policy.keep(plan, tile) {
            payload += source
                .index()
                .brick_bytes(window as usize * plan.tile_count() + tile);
            tiles += 1;
        }
    }
    let mut decoder = TiledDecoder::new(MaskSource { source, policy }, limits)?.with_workers(8);
    let mut frame = decoder.decode_frame(tick)?;
    if decoder.serial_fallbacks() != 0 {
        return Err("parallel fallback invalidates experiment".into());
    }
    let decode_ns = started.elapsed().as_nanos();
    let decode_cpu = elapsed_cpu(before);
    let before = thread_cpu();
    let started = Instant::now();
    let roi = policy.roi(plan);
    match policy {
        Coverage::Stripes(s) => interpolate_stripes(&mut frame, plan, s),
        Coverage::Roi(_) => frame = crop(&frame, plan.width as usize, roi),
        Coverage::Exact => (),
    }
    let render_ns = started.elapsed().as_nanos();
    let render_cpu = before
        .zip(thread_cpu())
        .map(|(a, b)| b.saturating_sub(a).to_string())
        .unwrap_or_default();
    Ok(SourceResult {
        pixels: frame,
        width: roi.width as usize,
        height: roi.height as usize,
        read: bytes.load(Ordering::Relaxed),
        payload,
        tiles,
        decode_ns,
        decode_cpu,
        render_ns,
        render_cpu,
        roi,
    })
}

#[derive(Clone, Copy)]
enum Cache {
    Rgb24,
    Rgb565,
    Rgb332,
    Gray,
    Yuv420,
    Down(usize),
}
impl Cache {
    fn name(self) -> String {
        match self {
            Self::Rgb24 => "rgb24".into(),
            Self::Rgb565 => "rgb565".into(),
            Self::Rgb332 => "rgb332".into(),
            Self::Gray => "gray8".into(),
            Self::Yuv420 => "yuv420".into(),
            Self::Down(f) => format!("down{f}"),
        }
    }
}
fn quant(v: u8, levels: u32) -> u32 {
    (u32::from(v) * levels + 127) / 255
}
fn expand(v: u32, levels: u32) -> u8 {
    ((v * 255 + levels / 2) / levels) as u8
}
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}
fn pack(frame: &[Rgb], w: usize, h: usize, format: Cache) -> Vec<u8> {
    match format {
        Cache::Rgb24 => frame.iter().flatten().copied().collect(),
        Cache::Rgb565 => frame
            .iter()
            .flat_map(|p| {
                (((quant(p[0], 31) << 11) | (quant(p[1], 63) << 5) | quant(p[2], 31)) as u16)
                    .to_le_bytes()
            })
            .collect(),
        Cache::Rgb332 => frame
            .iter()
            .map(|p| ((quant(p[0], 7) << 5) | (quant(p[1], 7) << 2) | quant(p[2], 3)) as u8)
            .collect(),
        Cache::Gray => frame
            .iter()
            .map(|p| {
                ((77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2]) + 128) >> 8)
                    as u8
            })
            .collect(),
        Cache::Down(f) => {
            let mut out = Vec::with_capacity(w.div_ceil(f) * h.div_ceil(f) * 3);
            for y in (0..h).step_by(f) {
                for x in (0..w).step_by(f) {
                    let mut sum = [0u32; 3];
                    let count = ((w - x).min(f) * (h - y).min(f)) as u32;
                    for yy in y..(y + f).min(h) {
                        for p in &frame[yy * w + x..yy * w + (x + f).min(w)] {
                            for c in 0..3 {
                                sum[c] += u32::from(p[c]);
                            }
                        }
                    }
                    out.extend(sum.map(|v| ((v + count / 2) / count) as u8));
                }
            }
            out
        }
        Cache::Yuv420 => {
            let mut out = vec![0; w * h + 2 * w.div_ceil(2) * h.div_ceil(2)];
            let cw = w.div_ceil(2);
            let plane = cw * h.div_ceil(2);
            for y in (0..h).step_by(2) {
                for x in (0..w).step_by(2) {
                    let (mut cb, mut cr, mut count) = (0i32, 0i32, 0);
                    for yy in y..(y + 2).min(h) {
                        for xx in x..(x + 2).min(w) {
                            let [r, g, b] = frame[yy * w + xx].map(i32::from);
                            out[yy * w + xx] = clip((77 * r + 150 * g + 29 * b + 128) >> 8);
                            cb += i32::from(clip(128 + ((-43 * r - 85 * g + 128 * b + 128) >> 8)));
                            cr += i32::from(clip(128 + ((128 * r - 107 * g - 21 * b + 128) >> 8)));
                            count += 1;
                        }
                    }
                    let i = (y / 2) * cw + x / 2;
                    out[w * h + i] = ((cb + count / 2) / count) as u8;
                    out[w * h + plane + i] = ((cr + count / 2) / count) as u8;
                }
            }
            out
        }
    }
}
fn unpack(bytes: &[u8], w: usize, h: usize, format: Cache) -> Vec<Rgb> {
    match format {
        Cache::Rgb24 => bytes.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect(),
        Cache::Rgb565 => bytes
            .chunks_exact(2)
            .map(|p| {
                let v = u32::from(u16::from_le_bytes([p[0], p[1]]));
                [
                    expand(v >> 11, 31),
                    expand((v >> 5) & 63, 63),
                    expand(v & 31, 31),
                ]
            })
            .collect(),
        Cache::Rgb332 => bytes
            .iter()
            .map(|&v| {
                let v = u32::from(v);
                [expand(v >> 5, 7), expand((v >> 2) & 7, 7), expand(v & 3, 3)]
            })
            .collect(),
        Cache::Gray => bytes.iter().map(|&v| [v; 3]).collect(),
        Cache::Down(f) => {
            let bw = w.div_ceil(f);
            let bh = h.div_ceil(f);
            let axis = |n: usize, limit: usize| {
                let numerator = (2 * n + 1) as i64 - f as i64;
                if numerator <= 0 {
                    (0, 0, 0i64)
                } else {
                    let a = (numerator / (2 * f) as i64) as usize;
                    if a >= limit - 1 {
                        (limit - 1, limit - 1, 0)
                    } else {
                        (a, a + 1, numerator % (2 * f) as i64)
                    }
                }
            };
            let mut out = Vec::with_capacity(w * h);
            let den = (2 * f) as i64;
            for y in 0..h {
                let (ya, yb, fy) = axis(y, bh);
                for x in 0..w {
                    let (xa, xb, fx) = axis(x, bw);
                    out.push(std::array::from_fn(|c| {
                        let get = |xx, yy| i64::from(bytes[(yy * bw + xx) * 3 + c]);
                        let a = get(xa, ya) * (den - fx) + get(xb, ya) * fx;
                        let b = get(xa, yb) * (den - fx) + get(xb, yb) * fx;
                        ((a * (den - fy) + b * fy + den * den / 2) / (den * den)) as u8
                    }));
                }
            }
            out
        }
        Cache::Yuv420 => {
            let cw = w.div_ceil(2);
            let plane = cw * h.div_ceil(2);
            let mut out = Vec::with_capacity(w * h);
            for y in 0..h {
                for x in 0..w {
                    let i = (y / 2) * cw + x / 2;
                    let l = i32::from(bytes[y * w + x]);
                    let cb = i32::from(bytes[w * h + i]) - 128;
                    let cr = i32::from(bytes[w * h + plane + i]) - 128;
                    out.push([
                        clip(l + ((359 * cr + 128) >> 8)),
                        clip(l - ((88 * cb + 183 * cr + 128) >> 8)),
                        clip(l + ((454 * cb + 128) >> 8)),
                    ]);
                }
            }
            out
        }
    }
}

fn quality(a: &[Rgb], b: &[Rgb]) -> (u64, u8) {
    assert_eq!(a.len(), b.len());
    let (mut sse, mut peak) = (0, 0);
    for (a, b) in a.iter().zip(b) {
        for c in 0..3 {
            let d = a[c].abs_diff(b[c]);
            sse += u64::from(d).pow(2);
            peak = peak.max(d);
        }
    }
    (sse, peak)
}
fn ppm(path: &Path, pixels: &[Rgb], w: usize, h: usize) -> Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    write!(f, "P6\n{w} {h}\n255\n")?;
    for p in pixels {
        f.write_all(p)?;
    }
    f.flush()?;
    Ok(())
}
fn images(
    out: &Path,
    name: &str,
    pixels: &[Rgb],
    w: usize,
    h: usize,
    focus: (u32, u32),
) -> Result<()> {
    let step = w.div_ceil(960).max(1);
    let mut small = Vec::new();
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            small.push(pixels[y * w + x]);
        }
    }
    ppm(
        &out.join(format!("{name}-preview.ppm")),
        &small,
        w.div_ceil(step),
        h.div_ceil(step),
    )?;
    let rect = TileRect {
        x: focus.0.min(w.saturating_sub(512) as u32),
        y: focus.1.min(h.saturating_sub(512) as u32),
        width: w.min(512) as u32,
        height: h.min(512) as u32,
    };
    ppm(
        &out.join(format!("{name}-crop.ppm")),
        &crop(pixels, w, rect),
        rect.width as usize,
        rect.height as usize,
    )
}

fn run() -> Result<()> {
    // Process CPU counters below are Linux ticks. Refuse a different clock
    // rather than silently assuming that a tick always means 10 ms.
    let clock = std::process::Command::new("getconf")
        .arg("CLK_TCK")
        .output()?;
    if !clock.status.success() || String::from_utf8_lossy(&clock.stdout).trim() != "100" {
        return Err("this Linux process-CPU probe requires CLK_TCK=100".into());
    }
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .get(1)
        .ok_or("FILE TICK OUTPUT_DIR [ROUNDS] [FOCUS_X FOCUS_Y]")?;
    let tick = args.get(2).ok_or("tick")?.parse::<u32>()?;
    let out = Path::new(args.get(3).ok_or("output")?);
    fs::create_dir_all(out)?;
    let rounds = args.get(4).map_or(Ok(3), |v| v.parse::<usize>())?;
    if !(1..=10).contains(&rounds) {
        return Err("rounds must be 1..10".into());
    }
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let mut reference = TiledDecoder::new(
        TiledFile::open(BufReader::new(File::open(path)?), &limits)?,
        limits,
    )?
    .with_workers(8);
    let plan = reference.plan();
    let truth = reference.decode_frame(tick)?;
    let focus = (
        args.get(5)
            .map_or(Ok((plan.width / 2).saturating_sub(256)), |v| {
                v.parse::<u32>()
            })?,
        args.get(6)
            .map_or(Ok((plan.height / 2).saturating_sub(256)), |v| {
                v.parse::<u32>()
            })?,
    );
    let mut sha = Sha256::default();
    for p in &truth {
        sha.update(p);
    }
    eprintln!(
        "reference_sha256={} tick={tick} width={} height={} threads=8",
        hex(&sha.finish()),
        plan.width,
        plan.height
    );
    println!("kind\tpolicy\tround\ttick\twidth\theight\tread_bytes\tpayload_bytes\tdecoded_tiles\tdecode_ns\tdecode_cpu_ns\trender_ns\trender_cpu_ns\tcache_bytes\tsamples\tsse\tmax_error\tfov_pixels\tcache_capacity_bytes");
    let policies = [
        Coverage::Exact,
        Coverage::Stripes(2),
        Coverage::Stripes(4),
        Coverage::Roi(2),
        Coverage::Roi(4),
    ];
    for round in 0..rounds {
        for offset in 0..policies.len() {
            let policy = policies[(offset + 2 * round) % policies.len()];
            let result = source_trial(path, tick, policy, limits)?;
            let expected = crop(&truth, plan.width as usize, result.roi);
            let (sse, peak) = quality(&expected, &result.pixels);
            if matches!(policy, Coverage::Exact | Coverage::Roi(_)) && sse != 0 {
                return Err("exact retained pixels changed".into());
            }
            let name = policy.name();
            println!("source\t{name}\t{round}\t{tick}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{sse}\t{peak}\t{}\t{}",result.width,result.height,result.read,result.payload,result.tiles,result.decode_ns,result.decode_cpu,result.render_ns,result.render_cpu,result.pixels.len()*3,result.pixels.len()*3,result.roi.pixels(),result.pixels.capacity()*3);
            if round == 0 {
                images(
                    out,
                    &name,
                    &result.pixels,
                    result.width,
                    result.height,
                    match policy {
                        Coverage::Roi(_) => (0, 0),
                        _ => (focus.0, focus.1),
                    },
                )?;
            }
        }
    }
    let formats = [
        Cache::Rgb24,
        Cache::Rgb565,
        Cache::Rgb332,
        Cache::Gray,
        Cache::Yuv420,
        Cache::Down(2),
        Cache::Down(4),
        Cache::Down(8),
    ];
    for round in 0..rounds {
        for offset in 0..formats.len() {
            let format = formats[(offset + 3 * round) % formats.len()];
            let before = thread_cpu();
            let started = Instant::now();
            let packed = pack(&truth, plan.width as usize, plan.height as usize, format);
            let pack_ns = started.elapsed().as_nanos();
            let pack_cpu = before
                .zip(thread_cpu())
                .map(|(a, b)| b.saturating_sub(a).to_string())
                .unwrap_or_default();
            let before = thread_cpu();
            let started = Instant::now();
            let restored = unpack(&packed, plan.width as usize, plan.height as usize, format);
            let unpack_ns = started.elapsed().as_nanos();
            let unpack_cpu = before
                .zip(thread_cpu())
                .map(|(a, b)| b.saturating_sub(a).to_string())
                .unwrap_or_default();
            let (sse, peak) = quality(&truth, &restored);
            if matches!(format, Cache::Rgb24) && sse != 0 {
                return Err("RGB24 roundtrip".into());
            }
            let name = format.name();
            println!("output\t{name}\t{round}\t{tick}\t{}\t{}\t0\t0\t0\t{pack_ns}\t{pack_cpu}\t{unpack_ns}\t{unpack_cpu}\t{}\t{}\t{sse}\t{peak}\t{}\t{}",plan.width,plan.height,packed.len(),restored.len()*3,plan.width as usize*plan.height as usize,packed.capacity());
            if round == 0 {
                images(
                    out,
                    &name,
                    &restored,
                    plan.width as usize,
                    plan.height as usize,
                    focus,
                )?;
            }
        }
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("decode_controls: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_reads_and_roi_keep_the_requested_time() {
        use vvf_container::{
            coded::{encode_samples_with, KeyPolicy},
            tiled::TiledWriter,
        };
        use vvf_core::Video;
        let limits = Limits::default();
        let plan = TilePlan::new(16, 8, 3, 4, 4, 3, &limits).unwrap();
        let frame = |t: u8| {
            (0..8u8)
                .flat_map(move |y| {
                    (0..16u8).map(move |x| [t * 50 + x * 3, t * 40 + y * 2, t * 30 + x + y])
                })
                .collect::<Vec<Rgb>>()
        };
        let truth = frame(2);
        let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
        for tile in 0..plan.tile_count() {
            let rect = plan.tile(tile);
            let video = Video {
                width: rect.width,
                height: rect.height,
                timebase_num: 1,
                timebase_den: 24,
                frames: (0..3).map(|t| crop(&frame(t), 16, rect)).collect(),
            };
            writer
                .append_brick(
                    &encode_samples_with(
                        &video,
                        KeyPolicy {
                            cuts: false,
                            max_interval: None,
                        },
                        &limits,
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let path = std::env::temp_dir().join(format!(
            "vvf-controls-{}-{}.vvf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&path, writer.finish().unwrap()).unwrap();
        let exact = source_trial(path.to_str().unwrap(), 2, Coverage::Exact, limits).unwrap();
        assert_eq!(exact.pixels, truth);
        for policy in [
            Coverage::Stripes(2),
            Coverage::Stripes(4),
            Coverage::Roi(2),
            Coverage::Roi(4),
        ] {
            let result = source_trial(path.to_str().unwrap(), 2, policy, limits).unwrap();
            assert_eq!(result.pixels, crop(&truth, 16, result.roi));
            assert!(result.tiles < exact.tiles);
            assert!(result.payload < exact.payload);
        }
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn packed_storage_and_roundtrip_bounds() {
        let frame: Vec<_> = (0..256)
            .map(|v| [v as u8, (255 - v) as u8, (v / 2) as u8])
            .collect();
        for (f, bytes, bound) in [
            (Cache::Rgb24, 768, 0),
            (Cache::Rgb565, 512, 4),
            (Cache::Rgb332, 256, 42),
        ] {
            let p = pack(&frame, 16, 16, f);
            assert_eq!(p.len(), bytes);
            assert!(quality(&frame, &unpack(&p, 16, 16, f)).1 <= bound);
        }
        assert_eq!(pack(&frame, 16, 16, Cache::Yuv420).len(), 384);
        assert_eq!(pack(&frame, 16, 16, Cache::Down(4)).len(), 48);
        for f in [
            Cache::Down(2),
            Cache::Down(4),
            Cache::Down(8),
            Cache::Yuv420,
        ] {
            let flat = vec![[100; 3]; 256];
            assert_eq!(unpack(&pack(&flat, 16, 16, f), 16, 16, f), flat);
        }
    }
    #[test]
    fn stripe_fill_uses_current_spatial_endpoints() {
        let plan = TilePlan::new(16, 4, 1, 4, 4, 1, &Limits::default()).unwrap();
        let mut frame = vec![[0; 3]; 64];
        for row in frame.chunks_mut(16) {
            for (x, p) in row.iter_mut().enumerate() {
                if x < 4 || x >= 12 {
                    *p = [(x * 10) as u8; 3];
                }
            }
        }
        interpolate_stripes(&mut frame, plan, 4);
        for row in frame.chunks(16) {
            for (x, p) in row.iter().enumerate() {
                assert_eq!(*p, [(x * 10) as u8; 3]);
            }
        }
    }
}
