//! VVF-AHD-002 G0b: how long does one dependent memory step take on this GPU, by memory kind?
//!
//! The brick decoder's range coder does, per bit: load a probability, branch, store it back,
//! and the next bit's address depends on the result. Alone on the iGPU that costs about 715
//! GPU cycles per bit (G0). This probe chases a random cycle of K dependent steps per lane
//! through one kind of memory and reports nanoseconds per step:
//!
//! - `ro`: read-only storage buffer, load only;
//! - `rw`: read-write storage buffer, load only;
//! - `rmw`: read-write storage buffer, load then store to the same word (the coder's pattern);
//! - `wg`: workgroup (shared local) memory, load then store;
//! - `private`: a private array, load then store.
//!
//! `--words W` is the cycle's size per lane (the working set), `--lanes N` the lanes, each
//! with its own cycle. Every lane's final index is checked against the CPU.
//!
//! ```text
//! cargo run --release -p vvf-accelerators --features gpu --example gpu_latency -- \
//!     --kind rmw --words 4096 --lanes 1 --steps 200000
//! ```
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;

const SHADER: &str = r#"
struct Params { lanes: u32, steps: u32, words: u32, pad: u32 }
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> ro: array<u32>;
@group(0) @binding(2) var<storage, read_write> rw: array<u32>;
@group(0) @binding(3) var<storage, read_write> out: array<u32>;
var<workgroup> wg: array<u32, WGWORDS>;
var<private> pv: array<u32, PVWORDS>;

@compute @workgroup_size(1)
fn chase(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lane = gid.x;
    if lane >= P.lanes { return; }
    let base = lane * P.words;
    let mask = P.words - 1u;
    var i = 0u;
    var acc = 0u;
    if KIND == 3u {
        for (var k = 0u; k < P.words; k = k + 1u) { wg[k] = ro[base + k]; }
    }
    if KIND == 4u {
        for (var k = 0u; k < P.words; k = k + 1u) { pv[k] = ro[base + k]; }
    }
    for (var s = 0u; s < P.steps; s = s + 1u) {
        var p = 0u;
        if KIND == 0u {
            p = ro[base + i];
        } else if KIND == 1u {
            p = rw[base + i];
        } else if KIND == 2u {
            p = rw[base + i];
            rw[base + i] = p + 0x10000u;
        } else if KIND == 3u {
            p = wg[i];
            wg[i] = p + 0x10000u;
        } else {
            p = pv[i];
            pv[i] = p + 0x10000u;
        }
        acc = acc + (p >> 16u);
        i = p & mask;
    }
    out[lane * 2u] = i;
    out[lane * 2u + 1u] = acc;
}
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut kind, mut words, mut lanes, mut steps, mut repeats) =
        (String::from("rmw"), 4096u32, 1u32, 200_000u32, 3u32);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--kind" => kind = value()?,
            "--words" => words = value()?.parse()?,
            "--lanes" => lanes = value()?.parse()?,
            "--steps" => steps = value()?.parse()?,
            "--repeats" => repeats = value()?.parse()?,
            _ => return Err(format!("unknown argument {a}").into()),
        }
    }
    let k = match kind.as_str() {
        "ro" => 0u32,
        "rw" => 1,
        "rmw" => 2,
        "wg" => 3,
        "private" => 4,
        _ => return Err("--kind ro|rw|rmw|wg|private".into()),
    };
    if !words.is_power_of_two()
        || words > 1 << 22
        || (k == 3 && words > 8192)
        || (k == 4 && words > 4096)
    {
        return Err("--words: a power of two; ≤ 8192 for wg, ≤ 4096 for private".into());
    }
    // One random cycle through all `words` slots per lane (Sattolo), low 16 bits = next index.
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n)) as u32
    };
    let mut table: Vec<u32> = Vec::with_capacity((words * lanes) as usize);
    let mut finals = Vec::new();
    for _ in 0..lanes {
        let mut perm: Vec<u32> = (0..words).collect();
        for i in (1..words).rev() {
            let j = rnd(i);
            perm.swap(i as usize, j as usize);
        }
        let mut next = vec![0u32; words as usize];
        for i in 0..words as usize {
            next[perm[i] as usize] = perm[(i + 1) % words as usize];
        }
        let mut i = 0u32;
        for _ in 0..steps {
            i = next[i as usize];
        }
        finals.push(i);
        table.extend_from_slice(&next);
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
    let al = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: None,
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: al.max_storage_buffer_binding_size,
                max_buffer_size: al.max_buffer_size,
                max_compute_workgroup_storage_size: al.max_compute_workgroup_storage_size,
                ..wgpu::Limits::downlevel_defaults()
            },
        },
        None,
    ))?;
    let source = SHADER
        .replace("KIND", &format!("{k}u"))
        .replace("WGWORDS", &(if k == 3 { words } else { 1 }).to_string())
        .replace("PVWORDS", &(if k == 4 { words } else { 1 }).to_string());
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: "chase",
    });
    if let Some(e) = pollster::block_on(device.pop_error_scope()) {
        return Err(format!("shader: {e}").into());
    }
    let bytes = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let usage =
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
    let ro = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &bytes(&table),
        usage,
    });
    let rw = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &bytes(&table),
        usage,
    });
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(lanes) * 8,
        usage,
        mapped_at_creation: false,
    });
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &bytes(&[lanes, steps, words, 0]),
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
                resource: ro.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: rw.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: out.as_entire_binding(),
            },
        ],
    });
    let mut walls = Vec::new();
    for r in 0..=repeats {
        // rmw changes the high bits only; restore anyway so every repeat chases the same cycle.
        queue.write_buffer(&rw, 0, &bytes(&table));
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
        size: u64::from(lanes) * 8,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, u64::from(lanes) * 8);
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
        .filter(|&l| got[l * 2] != finals[l])
        .count();
    walls.sort_by(f64::total_cmp);
    let wall = walls[walls.len() / 2];
    println!(
        "kind={kind} words={words} kib_per_lane={} lanes={lanes} steps={steps} wall_s={wall:.4} ns_per_step={:.1} wrong_lanes={wrong}",
        words / 256,
        wall * 1e9 / f64::from(steps)
    );
    if wrong != 0 {
        return Err("GPU chase differs from CPU".into());
    }
    Ok(())
}
