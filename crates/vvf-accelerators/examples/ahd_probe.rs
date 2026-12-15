//! VVF-AHD-001 Phase 0 probe: how fast can this host's GPU run a serial,
//! per-pixel lossless decode chain, one independent stream per GPU lane?
//!
//! The kernel is a stand-in for a block-samples brick, not the real decoder.
//! For each pixel and channel it does what the real chain does, in the same
//! serial order:
//! - MED prediction from the left, above and above-left samples just decoded;
//! - an activity context;
//! - an adaptive Golomb-Rice parameter from per-context sums;
//! - a bit-cursor read whose position depends on the previous code length;
//! - reconstruction and a context update.
//!
//! It leaves out range-coded flags, copy blocks, bias correction and colour
//! trees, and it wraps each stream's bits in a 64 KiB ring. It is therefore
//! cheaper than the real decoder and favours the GPU: its rate is an upper
//! bound on what a GPU brick backend (AHD-T01) could deliver.
//!
//! Every run checks the GPU's samples and bit cursors against the Rust
//! reference before it reports a rate.
//!
//! ```text
//! cargo run --release -p vvf-accelerators --features gpu --example ahd_probe -- \
//!     [--streams N] [--frames F] [--workgroup W] [--iterations I] [--seconds S] [--log FILE] [--cpu | --cpu-only]
//! ```
//!
//! - `--seconds S` keeps the GPU busy for S seconds. With `--log FILE` it
//!   writes `epoch_seconds pixels` after every dispatch, so a concurrent CPU
//!   decode can be matched against the GPU's work over the same interval.
//! - `--cpu` also times the Rust reference on one thread; `--cpu-only` stops
//!   there, so several copies can measure the CPU's whole capacity on the chain.
//!
//! 4K at 256² tiles has 135 independent bricks per window.
use std::io::Write;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wgpu::util::DeviceExt;

const WIDTH: u32 = 256;
const HEIGHT: u32 = 256;
const RING_WORDS: u32 = 16_384; // 64 KiB of bits per stream, a power of two
const CONTEXTS: usize = 48;

const SHADER: &str = r#"
struct Params { streams: u32, width: u32, height: u32, frames: u32 }
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> bits: array<u32>;
@group(0) @binding(2) var<storage, read_write> out: array<u32>;
@group(0) @binding(3) var<storage, read_write> cursor: array<u32>;

fn med(a: i32, b: i32, c: i32) -> i32 {
    let mx = max(a, b);
    let mn = min(a, b);
    if c >= mx { return mn; }
    if c <= mn { return mx; }
    return a + b - c;
}

@compute @workgroup_size(WORKGROUP)
fn decode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let s = gid.x;
    if s >= p.streams { return; }
    var sum: array<u32, 48>;
    var cnt: array<u32, 48>;
    for (var i = 0u; i < 48u; i++) { sum[i] = 8u; cnt[i] = 1u; }
    let base = s * RINGu;
    let obase = s * p.width * p.height;
    var pos = 0u;
    for (var f = 0u; f < p.frames; f++) {
        for (var y = 0u; y < p.height; y++) {
            var left = vec3<i32>(0);
            var upleft = vec3<i32>(0);
            for (var x = 0u; x < p.width; x++) {
                var up = vec3<i32>(0);
                if y > 0u {
                    let w = out[obase + (y - 1u) * p.width + x];
                    up = vec3<i32>(i32(w & 255u), i32((w >> 8u) & 255u), i32((w >> 16u) & 255u));
                }
                var pix = vec3<i32>(0);
                for (var ch = 0u; ch < 3u; ch++) {
                    let a = left[ch];
                    let b = up[ch];
                    let c = upleft[ch];
                    let pred = med(a, b, c);
                    let act = u32(abs(a - c) + abs(b - c));
                    let ctx = ch * 16u + min(32u - countLeadingZeros(act), 15u);
                    var k = 0u;
                    while k < 8u && (cnt[ctx] << k) < sum[ctx] { k++; }
                    let word = pos >> 5u;
                    let sh = pos & 31u;
                    var win = bits[base + (word & (RINGu - 1u))];
                    if sh != 0u {
                        win = (win << sh) | (bits[base + ((word + 1u) & (RINGu - 1u))] >> (32u - sh));
                    }
                    let pre = min(countLeadingZeros(win), 16u);
                    var v = pre << k;
                    if k > 0u { v = v | ((win << (pre + 1u)) >> (32u - k)); }
                    pos = pos + pre + 1u + k;
                    var r = i32(v >> 1u);
                    if (v & 1u) == 1u { r = -i32((v + 1u) >> 1u); }
                    pix[ch] = (pred + r) & 255;
                    sum[ctx] = sum[ctx] + v;
                    cnt[ctx] = cnt[ctx] + 1u;
                    if cnt[ctx] >= 64u { sum[ctx] = (sum[ctx] + 1u) >> 1u; cnt[ctx] = 32u; }
                }
                out[obase + y * p.width + x] = u32(pix.x) | (u32(pix.y) << 8u) | (u32(pix.z) << 16u);
                upleft = up;
                left = pix;
            }
        }
    }
    cursor[s] = pos;
}
"#;

fn med(a: i32, b: i32, c: i32) -> i32 {
    let (mx, mn) = (a.max(b), a.min(b));
    if c >= mx {
        mn
    } else if c <= mn {
        mx
    } else {
        a + b - c
    }
}

/// The Rust reference for one stream: the same chain, the same order.
fn reference(bits: &[u32], frames: u32, out: &mut [u32]) -> u32 {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut sum = [8u32; CONTEXTS];
    let mut cnt = [1u32; CONTEXTS];
    let mut pos = 0u32;
    for _ in 0..frames {
        for y in 0..h {
            let mut left = [0i32; 3];
            let mut upleft = [0i32; 3];
            for x in 0..w {
                let mut up = [0i32; 3];
                if y > 0 {
                    let v = out[(y - 1) * w + x];
                    up = [
                        (v & 255) as i32,
                        ((v >> 8) & 255) as i32,
                        ((v >> 16) & 255) as i32,
                    ];
                }
                let mut pix = [0i32; 3];
                for ch in 0..3 {
                    let (a, b, c) = (left[ch], up[ch], upleft[ch]);
                    let pred = med(a, b, c);
                    let act = ((a - c).abs() + (b - c).abs()) as u32;
                    let ctx = ch * 16 + (32 - act.leading_zeros()).min(15) as usize;
                    let mut k = 0u32;
                    while k < 8 && (cnt[ctx] << k) < sum[ctx] {
                        k += 1;
                    }
                    let word = pos >> 5;
                    let sh = pos & 31;
                    let mut win = bits[(word & (RING_WORDS - 1)) as usize];
                    if sh != 0 {
                        win = (win << sh)
                            | (bits[((word + 1) & (RING_WORDS - 1)) as usize] >> (32 - sh));
                    }
                    let pre = win.leading_zeros().min(16);
                    let mut v = pre << k;
                    if k > 0 {
                        v |= (win << (pre + 1)) >> (32 - k);
                    }
                    pos = pos.wrapping_add(pre + 1 + k);
                    let r = if v & 1 == 1 {
                        -(((v + 1) >> 1) as i32)
                    } else {
                        (v >> 1) as i32
                    };
                    pix[ch] = (pred + r) & 255;
                    sum[ctx] += v;
                    cnt[ctx] += 1;
                    if cnt[ctx] >= 64 {
                        sum[ctx] = (sum[ctx] + 1) >> 1;
                        cnt[ctx] = 32;
                    }
                }
                out[y * w + x] = pix[0] as u32 | ((pix[1] as u32) << 8) | ((pix[2] as u32) << 16);
                upleft = up;
                left = pix;
            }
        }
    }
    pos
}

struct Options {
    streams: u32,
    frames: u32,
    workgroup: u32,
    iterations: u32,
    seconds: f64,
    log: Option<String>,
    cpu: bool,
    cpu_only: bool,
}

fn parse() -> Result<Options, String> {
    let mut o = Options {
        streams: 135,
        frames: 1,
        workgroup: 1,
        iterations: 5,
        seconds: 0.0,
        log: None,
        cpu: false,
        cpu_only: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--streams" => o.streams = value()?.parse().map_err(|e| format!("{e}"))?,
            "--frames" => o.frames = value()?.parse().map_err(|e| format!("{e}"))?,
            "--workgroup" => o.workgroup = value()?.parse().map_err(|e| format!("{e}"))?,
            "--iterations" => o.iterations = value()?.parse().map_err(|e| format!("{e}"))?,
            "--seconds" => o.seconds = value()?.parse().map_err(|e| format!("{e}"))?,
            "--log" => o.log = Some(value()?),
            "--cpu" => o.cpu = true,
            "--cpu-only" => {
                o.cpu = true;
                o.cpu_only = true;
            }
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    if o.streams == 0 || o.frames == 0 || !matches!(o.workgroup, 1 | 2 | 4 | 8 | 16 | 32 | 64) {
        return Err("streams and frames must be positive; workgroup 1..64, a power of two".into());
    }
    Ok(o)
}

/// Deterministic xorshift bits, so every run decodes the same streams.
fn ring_bits(streams: u32) -> Vec<u32> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    (0..streams as usize * RING_WORDS as usize)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u32
        })
        .collect()
}

fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let o = parse()?;
    let pixels_per_stream = WIDTH * HEIGHT;
    let bits = ring_bits(o.streams);

    // Rust reference: checks the GPU, and optionally times one CPU thread.
    let mut expected = vec![0u32; (o.streams * pixels_per_stream) as usize];
    let mut cursors = Vec::with_capacity(o.streams as usize);
    let start = Instant::now();
    for s in 0..o.streams as usize {
        let ring = &bits[s * RING_WORDS as usize..(s + 1) * RING_WORDS as usize];
        let out =
            &mut expected[s * pixels_per_stream as usize..(s + 1) * pixels_per_stream as usize];
        cursors.push(reference(ring, o.frames, out));
    }
    let cpu_seconds = start.elapsed().as_secs_f64();
    let total_pixels = f64::from(o.streams) * f64::from(pixels_per_stream) * f64::from(o.frames);
    if o.cpu {
        println!(
            "cpu_reference streams={} frames={} seconds={:.3} pixels_per_second={:.0} ns_per_pixel={:.2}",
            o.streams,
            o.frames,
            cpu_seconds,
            total_pixels / cpu_seconds,
            cpu_seconds * 1e9 / total_pixels
        );
    }
    if o.cpu_only {
        return Ok(());
    }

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
    let info = adapter.get_info();
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("ahd-probe"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
                max_buffer_size: limits.max_buffer_size,
                ..wgpu::Limits::downlevel_defaults()
            },
        },
        None,
    ))?;
    eprintln!(
        "adapter: {} ({:?}, {:?}, driver {} {})",
        info.name, info.backend, info.device_type, info.driver, info.driver_info
    );

    let source = SHADER
        .replace("WORKGROUP", &o.workgroup.to_string())
        .replace("RINGu", &format!("{RING_WORDS}u"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ahd-probe"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("ahd-probe"),
        layout: None,
        module: &module,
        entry_point: "decode",
    });
    let params: Vec<u8> = [o.streams, WIDTH, HEIGHT, o.frames]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("params"),
        contents: &params,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let bit_bytes: Vec<u8> = bits.iter().flat_map(|v| v.to_le_bytes()).collect();
    let bit_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("bits"),
        contents: &bit_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let out_size = u64::from(o.streams) * u64::from(pixels_per_stream) * 4;
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("out"),
        size: out_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let cursor_size = u64::from(o.streams) * 4;
    let cursor = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cursor"),
        size: cursor_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("staging"),
        size: out_size + cursor_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ahd-probe"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: bit_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: out.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: cursor.as_entire_binding(),
            },
        ],
    });
    let dispatch = |readback: bool| {
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(o.streams.div_ceil(o.workgroup), 1, 1);
        }
        if readback {
            encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, out_size);
            encoder.copy_buffer_to_buffer(&cursor, 0, &staging, out_size, cursor_size);
        }
        queue.submit(Some(encoder.finish()));
        device.poll(wgpu::Maintain::Wait);
    };

    // Exactness first: one dispatch, read back, compare with the reference.
    dispatch(true);
    let (sender, receiver) = mpsc::channel();
    staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = sender.send(r);
    });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv_timeout(Duration::from_secs(60))??;
    {
        let mapped = staging.slice(..).get_mapped_range();
        let words: Vec<u32> = mapped
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let (samples, got_cursors) = words.split_at(expected.len());
        let wrong = samples
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .count();
        if wrong != 0 || got_cursors != cursors.as_slice() {
            return Err(format!(
                "GPU differs from the reference: {wrong} pixels, cursors equal: {}",
                got_cursors == cursors.as_slice()
            )
            .into());
        }
    }
    staging.unmap();
    eprintln!(
        "exact: {} pixels and {} cursors equal the Rust reference",
        expected.len(),
        cursors.len()
    );

    let mut log = match &o.log {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let per_dispatch = total_pixels;
    let mut times = Vec::new();
    let begin = Instant::now();
    loop {
        let t = Instant::now();
        dispatch(false);
        times.push(t.elapsed().as_secs_f64());
        if let Some(log) = log.as_mut() {
            writeln!(log, "{:.6} {}", epoch(), per_dispatch as u64)?;
            log.flush()?; // a concurrent run waits on the first line
        }
        let done = if o.seconds > 0.0 {
            begin.elapsed().as_secs_f64() >= o.seconds
        } else {
            times.len() >= o.iterations as usize
        };
        if done {
            break;
        }
    }
    if let Some(mut log) = log {
        log.flush()?;
    }
    let wall = begin.elapsed().as_secs_f64();
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    let uhd = 3840.0 * 2160.0;
    println!(
        "gpu streams={} workgroup={} frames={} dispatches={} median_s={:.4} min_s={:.4} pixels_per_second={:.0} ns_per_pixel_per_lane={:.1} uhd_frame_equivalents_per_s={:.3} sustained_pixels_per_second={:.0}",
        o.streams,
        o.workgroup,
        o.frames,
        times.len(),
        median,
        sorted[0],
        per_dispatch / median,
        median * 1e9 / (f64::from(pixels_per_stream) * f64::from(o.frames)),
        per_dispatch / median / uhd,
        per_dispatch * times.len() as f64 / wall
    );
    Ok(())
}
