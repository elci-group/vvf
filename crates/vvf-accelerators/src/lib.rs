//! Backend-neutral exact RGB8 linear reconstruction.
//!
//! The portable packed backend groups four samples in safe Rust. It is suitable
//! for compiler vectorization, but does not claim explicit intrinsic SIMD.
#![forbid(unsafe_code)]
use std::fmt;
use vvf_core::Rgb;

#[cfg(feature = "gpu")]
pub mod gpu;

pub const OPERATION: &str = "linear-rgb8";
pub const OPERATION_VERSION: u32 = 1;
pub const MAX_SPAN: u32 = 65_535;
pub const MAX_BATCH_SAMPLES: usize = 1 << 20;

/// Integer profile used by every backend. The bounded span makes all channel
/// products safe in signed 32-bit GPU arithmetic. Endpoints are included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinearSample {
    pub start: Rgb,
    pub end: Rgb,
    pub offset: u32,
    pub span: u32,
}
impl LinearSample {
    pub fn validate(&self) -> Result<()> {
        if self.span == 0 || self.span > MAX_SPAN || self.offset > self.span {
            return Err(Error::InvalidProfile);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Scalar,
    Packed,
    Gpu,
    Auto,
}

#[derive(Debug)]
pub enum Error {
    InvalidProfile,
    BatchTooLarge,
    Allocation,
    Unavailable(String),
    Backend(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidProfile => {
                f.write_str("linear-rgb8 profile requires span 1..65535 and offset <= span")
            }
            Self::BatchTooLarge => f.write_str("linear-rgb8 batch limit exceeded"),
            Self::Allocation => f.write_str("linear-rgb8 output allocation failed"),
            Self::Unavailable(message) => write!(f, "accelerator unavailable: {message}"),
            Self::Backend(message) => write!(f, "accelerator failed: {message}"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    pub operation: &'static str,
    pub version: u32,
    pub backend: Backend,
    pub device: String,
    /// True for software GPU adapters as well as CPU implementations.
    pub software: bool,
}

pub struct Accelerators {
    backend: Backend,
    #[cfg(feature = "gpu")]
    gpu: Option<gpu::Gpu>,
}
impl Accelerators {
    /// Auto conservatively chooses the scalar reference path. A faster backend
    /// is selected only explicitly until operation-specific measurements prove
    /// an end-to-end benefit.
    pub fn new(backend: Backend) -> Result<Self> {
        let backend = if backend == Backend::Auto {
            Backend::Scalar
        } else {
            backend
        };
        #[cfg(feature = "gpu")]
        let gpu = if backend == Backend::Gpu {
            Some(gpu::Gpu::new()?)
        } else {
            None
        };
        #[cfg(not(feature = "gpu"))]
        if backend == Backend::Gpu {
            return Err(Error::Unavailable("build does not enable gpu".into()));
        }
        Ok(Self {
            backend,
            #[cfg(feature = "gpu")]
            gpu,
        })
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Only executable operation/backend pairs for this initialized instance.
    pub fn capabilities(&self) -> Vec<Capability> {
        let (device, software) = match self.backend {
            Backend::Scalar | Backend::Auto => ("portable scalar CPU".to_owned(), true),
            Backend::Packed => (
                "portable packed CPU (compiler-vectorizable)".to_owned(),
                true,
            ),
            Backend::Gpu => {
                #[cfg(feature = "gpu")]
                {
                    let gpu = self.gpu.as_ref().expect("GPU backend initialized");
                    (gpu.name().to_owned(), gpu.is_software())
                }
                #[cfg(not(feature = "gpu"))]
                {
                    unreachable!("GPU construction rejects unavailable feature")
                }
            }
        };
        vec![Capability {
            operation: OPERATION,
            version: OPERATION_VERSION,
            backend: self.backend,
            device,
            software,
        }]
    }

    pub fn reconstruct(&self, samples: &[LinearSample]) -> Result<Vec<Rgb>> {
        validate_batch(samples)?;
        #[cfg(feature = "gpu")]
        if let Some(gpu) = &self.gpu {
            let mut out = Vec::new();
            out.try_reserve_exact(samples.len())
                .map_err(|_| Error::Allocation)?;
            for chunk in samples.chunks(gpu::MAX_BATCH) {
                out.extend(gpu.reconstruct(chunk)?);
            }
            return Ok(out);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(samples.len())
            .map_err(|_| Error::Allocation)?;
        if self.backend == Backend::Scalar {
            out.extend(
                samples
                    .iter()
                    .map(|s| vvf_core::interpolate_rgb(s.start, s.end, s.offset, s.span)),
            );
        } else {
            for chunk in samples.chunks(4) {
                let mut lanes = [[0; 4]; 3];
                for (channel, channel_lanes) in lanes.iter_mut().enumerate() {
                    for (lane, sample) in chunk.iter().enumerate() {
                        let numerator = (i32::from(sample.end[channel])
                            - i32::from(sample.start[channel]))
                            * sample.offset as i32;
                        let denominator = sample.span as i32;
                        let magnitude = (numerator.abs() + denominator / 2) / denominator;
                        let delta = if numerator < 0 { -magnitude } else { magnitude };
                        channel_lanes[lane] =
                            (i32::from(sample.start[channel]) + delta).clamp(0, 255) as u8;
                    }
                }
                out.extend(
                    lanes[0]
                        .iter()
                        .take(chunk.len())
                        .enumerate()
                        .map(|(lane, red)| [*red, lanes[1][lane], lanes[2][lane]]),
                );
            }
        }
        Ok(out)
    }
}

pub fn validate_batch(samples: &[LinearSample]) -> Result<()> {
    if samples.len() > MAX_BATCH_SAMPLES {
        return Err(Error::BatchTooLarge);
    }
    for sample in samples {
        sample.validate()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_matches_reference_for_ties_endpoints_descending_and_tail() {
        let mut samples = Vec::new();
        for (a, b) in [(0, 255), (255, 0), (10, 11), (11, 10), (255, 255), (0, 0)] {
            for span in [1, 2, 3, 4, 17, 255, 65535] {
                for offset in [0, 1, span / 2, span - 1, span] {
                    samples.push(LinearSample {
                        start: [a, b, 127],
                        end: [b, a, 128],
                        offset,
                        span,
                    });
                }
            }
        }
        samples.push(LinearSample {
            start: [1, 3, 5],
            end: [9, 7, 2],
            offset: 1,
            span: 2,
        });
        let scalar = Accelerators::new(Backend::Scalar)
            .unwrap()
            .reconstruct(&samples)
            .unwrap();
        let packed = Accelerators::new(Backend::Packed)
            .unwrap()
            .reconstruct(&samples)
            .unwrap();
        assert_eq!(scalar, packed);
        assert_eq!(scalar.last(), Some(&[5, 5, 3]));
    }
    #[test]
    fn invalid_profile_rejects_before_execution_and_empty_is_valid() {
        let accelerator = Accelerators::new(Backend::Auto).unwrap();
        assert_eq!(accelerator.backend(), Backend::Scalar);
        assert!(accelerator.reconstruct(&[]).unwrap().is_empty());
        for (offset, span) in [(0, 0), (1, 0), (2, 1), (65536, 65536), (0, u32::MAX)] {
            assert!(matches!(
                accelerator.reconstruct(&[LinearSample {
                    start: [0; 3],
                    end: [255; 3],
                    offset,
                    span
                }]),
                Err(Error::InvalidProfile)
            ));
        }
        assert_eq!(accelerator.capabilities()[0].operation, OPERATION);
        #[cfg(not(feature = "gpu"))]
        assert!(matches!(
            Accelerators::new(Backend::Gpu),
            Err(Error::Unavailable(_))
        ));
    }
    #[test]
    fn exhaustive_channel_rounding_for_short_spans() {
        let accelerator = Accelerators::new(Backend::Packed).unwrap();
        for span in [1, 2, 3, 5, 17] {
            let mut samples = Vec::new();
            for start in 0..=255u8 {
                for end in 0..=255u8 {
                    samples.push(LinearSample {
                        start: [start; 3],
                        end: [end; 3],
                        offset: span / 2,
                        span,
                    });
                }
            }
            let actual = accelerator.reconstruct(&samples).unwrap();
            for (sample, value) in samples.iter().zip(actual) {
                assert_eq!(
                    value,
                    vvf_core::interpolate_rgb(sample.start, sample.end, sample.offset, sample.span)
                );
            }
        }
    }
}
