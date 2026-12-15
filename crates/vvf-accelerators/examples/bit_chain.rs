//! VVF-AHD-002: what one range-coder bit costs on this GPU, with nothing else around it.
//!
//! The brick decoder spends about 0.5 µs (≈ 630 GPU cycles) per coder bit on the heaviest
//! brick. This probe decodes `--bits N` bits per lane from random bytes with VVF's binary
//! range decoder (15-bit probabilities, adaptation shift 5, renormalise below 2^24) and
//! reports nanoseconds per bit, for:
//!
//! - `--prob reg`: one adaptive probability held in a register (the pure arithmetic chain);
//! - `--prob mem`: 64 probabilities in device memory, chosen by the last 6 decoded bits
//!   (load, decide, store, as the decoder does);
//! - `--decide branch` (if/else, as the reference) or `--decide select` (branch-free).
//!
//! Every lane's final coder state and bit count are checked against the same decoder on the
//! CPU.
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;

const SHADER: &str = r#"
struct Params { lanes: u32, bits: u32, stride: u32, pad: u32 }
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> bytes: array<u32>;
@group(0) @binding(2) var<storage, read_write> probs: array<u32>;
@group(0) @binding(3) var<storage, read_write> out: array<u32>;

const MEM: bool = PROBMEM;
const SEL: bool = DECIDESEL;

var<private> code: u32;
var<private> range: u32;
var<private> at: u32;
var<private> boff: u32;

fn next_byte() -> u32 {
    let i = boff + at;
    at = at + 1u;
    return (bytes[i >> 2u] >> ((i & 3u) * 8u)) & 255u;
}

@compute @workgroup_size(1)
fn chain(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lane = gid.x;
    if lane >= P.lanes { return; }
    boff = lane * P.stride;
    at = 0u;
    range = 0xFFFFFFFFu;
    code = 0u;
    for (var i = 0u; i < 5u; i = i + 1u) { code = (code << 8u) | next_byte(); }
    let pbase = lane * 64u;
    var preg = 16384u;
    var ctx = 0u;
    var ones = 0u;
    for (var n = 0u; n < P.bits; n = n + 1u) {
        var p = preg;
        if MEM { p = probs[pbase + ctx]; }
        let bound = (range >> 15u) * p;
        var bit = 0u;
        var np = 0u;
        if SEL {
            let one = code >= bound;
            bit = select(0u, 1u, one);
            code = select(code, code - bound, one);
            range = select(bound, range - bound, one);
            np = select(p + ((32768u - p) >> 5u), p - (p >> 5u), one);
        } else if code < bound {
            range = bound;
            np = p + ((32768u - p) >> 5u);
        } else {
            code = code - bound;
            range = range - bound;
            np = p - (p >> 5u);
            bit = 1u;
        }
        if MEM { probs[pbase + ctx] = np; } else { preg = np; }
        loop {
            if range >= 16777216u { break; }
            range = range << 8u;
            code = (code << 8u) | next_byte();
        }
        ones = ones + bit;
        ctx = ((ctx << 1u) | bit) & 63u;
    }
    out[lane * 4u] = code;
    out[lane * 4u + 1u] = range;
    out[lane * 4u + 2u] = at;
    out[lane * 4u + 3u] = ones;
}
"#;

/// The same decoder on the CPU: (code, range, bytes read, ones).
fn reference(stream: &[u8], bits: u32, mem: bool) -> [u32; 4] {
    let mut at = 0usize;
    let mut next = || {
        let b = stream[at];
        at += 1;
        u32::from(b)
    };
    let (mut code, mut range) = (0u32, u32::MAX);
    for _ in 0..5 {
        code = (code << 8) | next();
    }
    let mut probs = [16384u32; 64];
    let (mut preg, mut ctx, mut ones) = (16384u32, 0usize, 0u32);
    for _ in 0..bits {
        let p = if mem { probs[ctx] } else { preg };
        let bound = (range >> 15) * p;
        let (bit, np) = if code < bound {
            range = bound;
            (0, p + ((32768 - p) >> 5))
        } else {
            code -= bound;
            range -= bound;
            (1, p - (p >> 5))
        };
        if mem {
            probs[ctx] = np;
        } else {
            preg = np;
        }
        while range < 1 << 24 {
            range <<= 8;
            code = (code << 8) | next();
        }
        ones += bit;
        ctx = ((ctx << 1) | bit as usize) & 63;
    }
    [code, range, at as u32, ones]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut prob, mut decide, mut lanes, mut bits, mut repeats) = (
        String::from("reg"),
        String::from("branch"),
        1u32,
        1_000_000u32,
        3u32,
    );
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--prob" => prob = value()?,
            "--decide" => decide = value()?,
            "--lanes" => lanes = value()?.parse()?,
            "--bits" => bits = value()?.parse()?,
            "--repeats" => repeats = value()?.parse()?,
            _ => return Err(format!("unknown argument {a}").into()),
        }
    }
    let mem = match prob.as_str() {
        "reg" => false,
        "mem" => true,
        _ => return Err("--prob reg|mem".into()),
    };
    let sel = match decide.as_str() {
        "branch" => false,
        "select" => true,
        _ => return Err("--decide branch|select".into()),
    };
    // Random bytes: at most one byte per decoded bit plus the 5-byte start.
    let stride = (bits as usize + 64).next_multiple_of(4);
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let stream: Vec<u8> = (0..stride * lanes as usize)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        })
        .collect();
    let expected: Vec<[u32; 4]> = (0..lanes as usize)
        .map(|l| reference(&stream[l * stride..(l + 1) * stride], bits, mem))
        .collect();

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
            label: None,
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: al.max_storage_buffer_binding_size,
                max_buffer_size: al.max_buffer_size,
                ..wgpu::Limits::downlevel_defaults()
            },
        },
        None,
    ))?;
    let source = SHADER
        .replace("PROBMEM", if mem { "true" } else { "false" })
        .replace("DECIDESEL", if sel { "true" } else { "false" });
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: "chain",
    });
    if let Some(e) = pollster::block_on(device.pop_error_scope()) {
        return Err(format!("shader: {e}").into());
    }
    let usage =
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
    let words = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let byte_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &stream,
        usage,
    });
    let init_probs = vec![16384u32; 64 * lanes as usize];
    let prob_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &words(&init_probs),
        usage,
    });
    let out_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(lanes) * 16,
        usage,
        mapped_at_creation: false,
    });
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &words(&[lanes, bits, stride as u32, 0]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: byte_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: prob_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: out_buf.as_entire_binding(),
            },
        ],
    });
    let mut walls = Vec::new();
    for r in 0..=repeats {
        queue.write_buffer(&prob_buf, 0, &words(&init_probs));
        let t = Instant::now();
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(lanes, 1, 1);
        }
        queue.submit(Some(encoder.finish()));
        device.poll(wgpu::Maintain::Wait);
        if r > 0 {
            walls.push(t.elapsed().as_secs_f64());
        }
    }
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(lanes) * 16,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_buffer_to_buffer(&out_buf, 0, &staging, 0, u64::from(lanes) * 16);
    queue.submit(Some(encoder.finish()));
    let (sender, receiver) = mpsc::channel();
    staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = sender.send(r);
    });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv_timeout(Duration::from_secs(60))??;
    let got: Vec<u32> = staging
        .slice(..)
        .get_mapped_range()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let wrong = (0..lanes as usize)
        .filter(|&l| got[l * 4..l * 4 + 4] != expected[l])
        .count();
    walls.sort_by(f64::total_cmp);
    let wall = walls[walls.len() / 2];
    println!(
        "prob={prob} decide={decide} lanes={lanes} bits={bits} wall_s={wall:.4} ns_per_bit={:.1} gpu_cycles_per_bit_at_1250MHz={:.0} bytes_per_bit={:.3} wrong_lanes={wrong}",
        wall * 1e9 / f64::from(bits),
        wall * 1.25e9 / f64::from(bits),
        f64::from(expected[0][2]) / f64::from(bits)
    );
    if wrong != 0 {
        return Err("GPU chain differs from CPU".into());
    }
    Ok(())
}
