//! Optional exact field reconstruction with batched linear interpolation.
//!
//! Scene composition and all non-linear gate kinds retain the scalar reference.
use crate::{checked_add, checked_mul, reserve, Decoder};
use std::mem::size_of;
use vvf_accelerators::{Accelerators, Backend, LinearSample};
use vvf_core::{Error, GateKind, Rgb};

/// The requested backend is explicit; the resolved backend reports what ran.
#[derive(Debug)]
pub struct AcceleratedFrame {
    pub pixels: Vec<Rgb>,
    pub requested_backend: Backend,
    pub resolved_backend: Backend,
    pub accelerated_samples: usize,
    pub fallback: Option<&'static str>,
}

const BATCH: usize = 65_536;
impl Decoder {
    /// Reconstruct one tick with exact integer linear interpolation. Auto keeps
    /// the portable reference when composition or the scratch budget requires it.
    /// Reuse `decode_frame_with_accelerators` to avoid rebuilding GPU resources.
    pub fn decode_frame_accelerated(
        &self,
        timestamp: u32,
        backend: Backend,
    ) -> Result<AcceleratedFrame, Error> {
        if self.scene.modulation.is_some()
            || self.scene.gain.is_some()
            || self.scene.regional_gain.is_some()
            || !self.scene.motion.is_empty()
        {
            if backend == Backend::Auto {
                return self.reference_frame(
                    timestamp,
                    backend,
                    "scene composition uses scalar reference",
                );
            }
            return Err(Error::Invalid(
                "accelerated field requires no scene composition",
            ));
        }
        let accelerators = Accelerators::new(backend).map_err(|e| Error::Io(e.to_string()))?;
        self.decode_frame_with_accelerators(timestamp, backend, &accelerators)
    }

    fn reference_frame(
        &self,
        timestamp: u32,
        requested: Backend,
        reason: &'static str,
    ) -> Result<AcceleratedFrame, Error> {
        Ok(AcceleratedFrame {
            pixels: self.decode_frame(timestamp)?,
            requested_backend: requested,
            resolved_backend: Backend::Scalar,
            accelerated_samples: 0,
            fallback: Some(reason),
        })
    }

    /// Batches only Linear gates in a validated field. The output still contains
    /// every pixel in canonical row-major order. No prior frames are replayed.
    pub fn decode_frame_with_accelerators(
        &self,
        timestamp: u32,
        requested: Backend,
        accelerators: &Accelerators,
    ) -> Result<AcceleratedFrame, Error> {
        if timestamp >= self.programme().frame_count {
            return Err(Error::Invalid("timestamp outside programme"));
        }
        if self.scene.modulation.is_some()
            || self.scene.gain.is_some()
            || self.scene.regional_gain.is_some()
            || !self.scene.motion.is_empty()
        {
            if requested == Backend::Auto {
                return self.reference_frame(
                    timestamp,
                    requested,
                    "scene composition uses scalar reference",
                );
            }
            return Err(Error::Invalid(
                "accelerated field requires no scene composition",
            ));
        }
        let count = self.programme().pixels.len();
        let batch = count.min(BATCH);
        // Account output plus input, indices and returned batch; backend-internal
        // GPU packing/upload/readback staging gets a conservative 128-byte allowance
        // per sample; adapter/runtime overhead is not an OS/RSS guarantee.
        let per_sample = size_of::<LinearSample>() + size_of::<usize>() + size_of::<Rgb>() + 128;
        let bytes = checked_add(
            checked_mul(count, size_of::<Rgb>())?,
            checked_mul(batch, per_sample)?,
        )?;
        if bytes > self.limits.max_output_bytes {
            if requested == Backend::Auto {
                return self.reference_frame(
                    timestamp,
                    requested,
                    "accelerator scratch exceeds decoder budget",
                );
            }
            return Err(Error::Limit("accelerated frame and scratch bytes"));
        }
        let mut pixels = reserve(count)?;
        pixels.resize(count, [0; 3]);
        let mut inputs = reserve(batch)?;
        let mut indices = reserve(batch)?;
        let mut work = 0usize;
        let mut accelerated_samples = 0usize;
        for (index, gates) in self.programme().pixels.iter().enumerate() {
            #[cfg(feature = "mesut")]
            if self
                .cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(Error::Limit("Mesut compute task cancelled or failed"));
            }
            let lookup = usize::BITS as usize - gates.len().leading_zeros() as usize + 1;
            let insertion = gates.partition_point(|gate| gate.start <= timestamp);
            let gate = gates
                .get(
                    insertion
                        .checked_sub(1)
                        .ok_or(Error::Invalid("missing active gate"))?,
                )
                .ok_or(Error::Invalid("gate index"))?;
            let evaluation = match &gate.kind {
                GateKind::PiecewiseLinear { knots } => checked_add(knots.len(), 1)?,
                _ => 1,
            };
            work = checked_add(work, checked_add(lookup, evaluation)?)?;
            if work > self.limits.max_work {
                return Err(Error::Limit("decode work"));
            }
            if let GateKind::Linear { end } = &gate.kind {
                let span = gate.end - gate.start - 1;
                if span <= 65_535 {
                    inputs.push(LinearSample {
                        start: gate.reference,
                        end: *end,
                        offset: timestamp - gate.start,
                        span,
                    });
                    indices.push(index);
                } else {
                    pixels[index] = gate.sample(timestamp)?;
                }
            } else {
                pixels[index] = gate.sample(timestamp)?;
            }
            if inputs.len() == batch {
                accelerated_samples += flush(accelerators, &mut inputs, &mut indices, &mut pixels)?;
            }
        }
        accelerated_samples += flush(accelerators, &mut inputs, &mut indices, &mut pixels)?;
        Ok(AcceleratedFrame {
            pixels,
            requested_backend: requested,
            resolved_backend: if accelerated_samples == 0 {
                Backend::Scalar
            } else {
                accelerators.backend()
            },
            accelerated_samples,
            fallback: (accelerated_samples == 0).then_some("no eligible bounded linear samples"),
        })
    }
}
fn flush(
    accelerators: &Accelerators,
    inputs: &mut Vec<LinearSample>,
    indices: &mut Vec<usize>,
    pixels: &mut [Rgb],
) -> Result<usize, Error> {
    if inputs.is_empty() {
        return Ok(0);
    }
    let values = accelerators
        .reconstruct(inputs)
        .map_err(|e| Error::Io(e.to_string()))?;
    if values.len() != indices.len() {
        return Err(Error::Invalid("accelerator result sample count"));
    }
    let count = values.len();
    for (index, value) in indices.iter().zip(values) {
        pixels[*index] = value;
    }
    inputs.clear();
    indices.clear();
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::{GainCurve, Gate, Limits, Programme, Scene};
    fn decoder(limits: Limits) -> Decoder {
        let kinds = vec![
            GateKind::Linear { end: [0, 255, 100] },
            GateKind::Constant,
            GateKind::Raw {
                samples: vec![[100, 20, 30], [3, 4, 5], [6, 7, 8], [9, 10, 11]],
            },
            GateKind::PiecewiseLinear {
                knots: vec![(0, [100, 20, 30]), (1, [0, 255, 99]), (3, [255, 0, 200])],
            },
        ];
        Decoder::new(
            Programme {
                width: 4,
                height: 1,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 4,
                pixels: kinds
                    .into_iter()
                    .map(|kind| {
                        vec![Gate {
                            start: 0,
                            end: 4,
                            reference: [100, 20, 30],
                            kind,
                        }]
                    })
                    .collect(),
            },
            limits,
        )
        .unwrap()
    }
    #[test]
    fn packed_and_scalar_match_reference_on_all_gate_kinds_and_direct_seeks() {
        let decoder = decoder(Limits::default());
        for backend in [Backend::Scalar, Backend::Packed] {
            for tick in [3, 0, 2, 1] {
                let result = decoder.decode_frame_accelerated(tick, backend).unwrap();
                assert_eq!(result.pixels, decoder.decode_frame(tick).unwrap());
                assert_eq!(result.accelerated_samples, 1);
            }
        }
        assert!(decoder
            .decode_frame_accelerated(4, Backend::Packed)
            .is_err());
    }
    #[test]
    fn composition_and_tight_scratch_use_only_explicit_auto_fallback() {
        let reference = decoder(Limits::default());
        let mut scene: Scene = reference.scene().clone();
        scene.gain = Some(GainCurve {
            knots: vec![(0, [256; 3]), (3, [256; 3])],
        });
        let composed = Decoder::new_scene(scene, Limits::default()).unwrap();
        assert!(composed
            .decode_frame_accelerated(1, Backend::Packed)
            .is_err());
        let result = composed.decode_frame_accelerated(1, Backend::Auto).unwrap();
        assert_eq!(result.pixels, composed.decode_frame(1).unwrap());
        assert!(result.fallback.is_some());
        let mut tight = reference.clone();
        tight.limits.max_output_bytes = 20;
        assert!(tight.decode_frame_accelerated(1, Backend::Packed).is_err());
        assert_eq!(
            tight
                .decode_frame_accelerated(1, Backend::Auto)
                .unwrap()
                .pixels,
            tight.decode_frame(1).unwrap()
        );
    }
    #[test]
    fn chunks_large_frames_and_reports_wide_span_reference_fallback() {
        let gate = Gate {
            start: 0,
            end: 4,
            reference: [100, 20, 30],
            kind: GateKind::Linear { end: [0, 255, 100] },
        };
        let many = Decoder::new(
            Programme {
                width: 257,
                height: 257,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 4,
                pixels: vec![vec![gate]; 257 * 257],
            },
            Limits::default(),
        )
        .unwrap();
        let result = many.decode_frame_accelerated(1, Backend::Packed).unwrap();
        assert_eq!(result.accelerated_samples, 257 * 257);
        assert_eq!(result.pixels, many.decode_frame(1).unwrap());
        let wide = Decoder::new(
            Programme {
                width: 1,
                height: 1,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 65537,
                pixels: vec![vec![Gate {
                    start: 0,
                    end: 65537,
                    reference: [255, 0, 127],
                    kind: GateKind::Linear { end: [0, 255, 0] },
                }]],
            },
            Limits {
                max_frames: 65537,
                ..Limits::default()
            },
        )
        .unwrap();
        let result = wide
            .decode_frame_accelerated(32768, Backend::Packed)
            .unwrap();
        assert_eq!(result.pixels, wide.decode_frame(32768).unwrap());
        assert_eq!(result.accelerated_samples, 0);
        assert_eq!(result.resolved_backend, Backend::Scalar);
        assert!(result.fallback.is_some());
    }
    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_field_frames_match_the_portable_decoder_when_available() {
        let runtime = match Accelerators::new(Backend::Gpu) {
            Ok(runtime) => runtime,
            Err(error) => {
                eprintln!("GPU decoder test unavailable: {error}");
                return;
            }
        };
        let decoder = decoder(Limits::default());
        for tick in [3, 0, 1, 2] {
            let result = decoder
                .decode_frame_with_accelerators(tick, Backend::Gpu, &runtime)
                .unwrap();
            assert_eq!(result.resolved_backend, Backend::Gpu);
            assert_eq!(result.pixels, decoder.decode_frame(tick).unwrap());
        }
    }
}
