//! Integer-only GPU reconstruction through wgpu. No unsafe host casts.
use crate::{Error, LinearSample};
use std::sync::{mpsc, Mutex};
use wgpu::util::DeviceExt;

pub const MAX_BATCH: usize = 131_072;
const SHADER: &str = r#"
@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<storage, read_write> results: array<u32>;
fn channel(a: u32, b: u32, offset: u32, span: u32) -> u32 {
    let numerator = (i32(b) - i32(a)) * i32(offset);
    let denominator = i32(span);
    var delta: i32;
    if numerator >= 0 {
        delta = (numerator + denominator / 2) / denominator;
    } else {
        delta = -((-numerator + denominator / 2) / denominator);
    }
    return u32(clamp(i32(a) + delta, 0, 255));
}
@compute @workgroup_size(64)
fn reconstruct(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let id = invocation.x;
    if id >= arrayLength(&results) { return; }
    let at = id * 8u;
    let offset = source[at + 6u];
    let span = source[at + 7u];
    let r = channel(source[at], source[at + 3u], offset, span);
    let g = channel(source[at + 1u], source[at + 4u], offset, span);
    let b = channel(source[at + 2u], source[at + 5u], offset, span);
    results[id] = r | (g << 8u) | (b << 16u);
}
"#;

/// Adapter-backed compute device. `is_software` distinguishes a CPU adapter
/// such as lavapipe from physical GPU execution; both run the same shader.
pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    name: String,
    software: bool,
    execution: Mutex<()>,
}
impl Gpu {
    pub fn new() -> Result<Self, Error> {
        pollster::block_on(Self::new_async())
    }
    async fn new_async() -> Result<Self, Error> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL | wgpu::Backends::DX12,
            ..Default::default()
        });
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        };
        let adapter = match instance.request_adapter(&options).await {
            Some(adapter) => adapter,
            None => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..options
                })
                .await
                .ok_or_else(|| Error::Unavailable("no compatible compute adapter".into()))?,
        };
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("vvf-integer-reconstruction"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::downlevel_defaults(),
                },
                None,
            )
            .await
            .map_err(|e| Error::Unavailable(e.to_string()))?;
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vvf-linear-rgb8"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("vvf-linear-rgb8"),
            layout: None,
            module: &module,
            entry_point: "reconstruct",
        });
        let validation = device.pop_error_scope().await;
        let allocation = device.pop_error_scope().await;
        if let Some(error) = validation.or(allocation) {
            return Err(Error::Backend(error.to_string()));
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            name: format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type),
            software: info.device_type == wgpu::DeviceType::Cpu,
            execution: Mutex::new(()),
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn is_software(&self) -> bool {
        self.software
    }

    pub fn reconstruct(&self, input: &[LinearSample]) -> Result<Vec<[u8; 3]>, Error> {
        if input.len() > MAX_BATCH {
            return Err(Error::BatchTooLarge);
        }
        if input
            .iter()
            .any(|s| s.span == 0 || s.span > 65_535 || s.offset > s.span)
        {
            return Err(Error::InvalidProfile);
        }
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let _execution = self
            .execution
            .lock()
            .map_err(|_| Error::Backend("GPU execution lock poisoned".into()))?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(input.len() * 32)
            .map_err(|_| Error::Allocation)?;
        for sample in input {
            for value in sample
                .start
                .iter()
                .chain(sample.end.iter())
                .map(|v| u32::from(*v))
                .chain([sample.offset, sample.span])
            {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        let size = (input.len() * 4) as u64;
        self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let source = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vvf-linear-input"),
                contents: &bytes,
                usage: wgpu::BufferUsages::STORAGE,
            });
        let output = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vvf-linear-output"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vvf-linear-readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vvf-linear-bindings"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: source.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vvf-linear-dispatch"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("vvf-linear-reconstruct"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups((input.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, size);
        self.queue.submit(Some(encoder.finish()));
        let (sender, receiver) = mpsc::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        self.device.poll(wgpu::Maintain::Wait);
        let validation = pollster::block_on(self.device.pop_error_scope());
        let allocation = pollster::block_on(self.device.pop_error_scope());
        if let Some(error) = validation.or(allocation) {
            return Err(Error::Backend(error.to_string()));
        }
        receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|e| Error::Backend(e.to_string()))?
            .map_err(|e| Error::Backend(e.to_string()))?;
        let mapped = staging.slice(..).get_mapped_range();
        let mut result = Vec::new();
        result
            .try_reserve_exact(input.len())
            .map_err(|_| Error::Allocation)?;
        // The readback allocation is exactly four bytes per sample.
        for bytes in mapped.chunks(4) {
            result.push([bytes[0], bytes[1], bytes[2]]);
        }
        drop(mapped);
        staging.unmap();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_matches_reference_integer_rounding_and_tail_batches() {
        let gpu = match Gpu::new() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("GPU adapter unavailable: {error}");
                return;
            }
        };
        eprintln!(
            "GPU adapter: {}; software={}",
            gpu.name(),
            gpu.is_software()
        );
        let mut samples = Vec::new();
        for span in [1, 2, 3, 17, 255, 1024, 65_535] {
            for offset in [0, span / 2, span] {
                for (start, end) in [([0, 255, 1], [255, 0, 254]), ([255, 128, 0], [0, 127, 255])] {
                    samples.push(LinearSample {
                        start,
                        end,
                        offset,
                        span,
                    });
                }
            }
        }
        // 42 samples deliberately exercise a partial workgroup.
        let expected: Vec<_> = samples
            .iter()
            .map(|s| vvf_core::interpolate_rgb(s.start, s.end, s.offset, s.span))
            .collect();
        assert_eq!(gpu.reconstruct(&samples).unwrap(), expected);
        assert!(gpu.reconstruct(&[]).unwrap().is_empty());
        assert!(gpu
            .reconstruct(&[LinearSample {
                start: [0; 3],
                end: [255; 3],
                offset: 0,
                span: 0
            }])
            .is_err());
    }
}
