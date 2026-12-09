//! Reproducible microbenchmark for the 240x135 RGB reconstruction workload.
//!
//! Run with `cargo run --release -p vvf-accelerators --example benchmark`.
//! Add `--features gpu` to enable the optional wgpu backend.

use std::error::Error;
use std::hint::black_box;
use std::time::{Duration, Instant};

use vvf_accelerators::{Accelerators, Backend, LinearSample};

const WIDTH: usize = 240;
const HEIGHT: usize = 135;
const DEFAULT_WARMUP: usize = 3;
const DEFAULT_ITERATIONS: usize = 15;

#[derive(Clone, Copy)]
struct Options {
    warmup: usize,
    iterations: usize,
    backend: Selection,
    samples: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    All,
    Scalar,
    Packed,
    Gpu,
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = parse_args()?;
    let samples = workload(options.samples);
    let scalar = Accelerators::new(Backend::Scalar)?;
    let expected = scalar.reconstruct(&samples)?;

    println!("backend,device,software,samples,warmup,iterations,median_us,min_us,max_us,samples_per_second");
    match options.backend {
        Selection::All => {
            run_cpu(Backend::Scalar, &samples, &expected, options)?;
            run_cpu(Backend::Packed, &samples, &expected, options)?;
            run_gpu(&samples, &expected, options)?;
        }
        Selection::Scalar => run_cpu(Backend::Scalar, &samples, &expected, options)?,
        Selection::Packed => run_cpu(Backend::Packed, &samples, &expected, options)?,
        Selection::Gpu => run_gpu(&samples, &expected, options)?,
    }
    Ok(())
}

fn parse_args() -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        warmup: DEFAULT_WARMUP,
        iterations: DEFAULT_ITERATIONS,
        backend: Selection::All,
        samples: WIDTH * HEIGHT,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--warmup" => options.warmup = parse_count("--warmup", args.next())?,
            "--iterations" => options.iterations = parse_count("--iterations", args.next())?,
            "--samples" => options.samples = parse_count("--samples", args.next())?,
            "--backend" => {
                options.backend = match args.next().as_deref() {
                    Some("all") => Selection::All,
                    Some("scalar") => Selection::Scalar,
                    Some("packed") => Selection::Packed,
                    Some("gpu") => Selection::Gpu,
                    Some(other) => return Err(format!("unknown backend: {other}").into()),
                    None => return Err("--backend requires all, scalar, packed, or gpu".into()),
                };
            }
            "--help" | "-h" => {
                println!("Usage: benchmark [--backend all|scalar|packed|gpu] [--warmup N] [--iterations N] [--samples N]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}; use --help").into()),
        }
    }
    if options.iterations == 0 {
        return Err("--iterations must be greater than zero".into());
    }
    if options.samples == 0 || options.samples > vvf_accelerators::MAX_BATCH_SAMPLES {
        return Err(format!(
            "--samples must be 1..={}",
            vvf_accelerators::MAX_BATCH_SAMPLES
        )
        .into());
    }
    Ok(options)
}

fn parse_count(option: &str, value: Option<String>) -> Result<usize, Box<dyn Error>> {
    value
        .ok_or_else(|| format!("{option} requires a number"))?
        .parse::<usize>()
        .map_err(|error| format!("invalid {option} value: {error}").into())
}

fn workload(count: usize) -> Vec<LinearSample> {
    (0..count)
        .map(|index| {
            let i = index as u32;
            let span = 1 + (i.wrapping_mul(31) % 65_535);
            LinearSample {
                start: [
                    (i.wrapping_mul(17) & 255) as u8,
                    (i.wrapping_mul(29).wrapping_add(37) & 255) as u8,
                    (i.wrapping_mul(47).wrapping_add(91) & 255) as u8,
                ],
                end: [
                    (i.wrapping_mul(53).wrapping_add(11) & 255) as u8,
                    (i.wrapping_mul(7).wrapping_add(149) & 255) as u8,
                    (i.wrapping_mul(23).wrapping_add(203) & 255) as u8,
                ],
                offset: i.wrapping_mul(13) % (span + 1),
                span,
            }
        })
        .collect()
}

fn run_cpu(
    backend: Backend,
    samples: &[LinearSample],
    expected: &[[u8; 3]],
    options: Options,
) -> Result<(), Box<dyn Error>> {
    let runtime = Accelerators::new(backend)?;
    run_initialized(&runtime, samples, expected, options)
}

fn run_gpu(
    samples: &[LinearSample],
    expected: &[[u8; 3]],
    options: Options,
) -> Result<(), Box<dyn Error>> {
    #[cfg(feature = "gpu")]
    {
        match Accelerators::new(Backend::Gpu) {
            Ok(runtime) => run_initialized(&runtime, samples, expected, options),
            Err(error) => {
                eprintln!("GPU unavailable: {error}");
                Ok(())
            }
        }
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (samples, expected, options);
        eprintln!("GPU unavailable: rebuild with --features gpu");
        Ok(())
    }
}

fn run_initialized(
    runtime: &Accelerators,
    samples: &[LinearSample],
    expected: &[[u8; 3]],
    options: Options,
) -> Result<(), Box<dyn Error>> {
    let capabilities = runtime.capabilities();
    let capability = &capabilities[0];
    let check = runtime.reconstruct(samples)?;
    if check != expected {
        return Err(format!(
            "{} output did not match scalar reference",
            capability.backend.label()
        )
        .into());
    }

    for _ in 0..options.warmup {
        black_box(runtime.reconstruct(black_box(samples))?);
    }
    let mut times = Vec::with_capacity(options.iterations);
    for _ in 0..options.iterations {
        let start = Instant::now();
        let output = runtime.reconstruct(black_box(samples))?;
        black_box(output);
        times.push(start.elapsed());
    }
    times.sort_unstable();
    let min = times[0];
    let median = times[times.len() / 2];
    let max = times[times.len() - 1];
    let rate = samples.len() as f64 / median.as_secs_f64();
    println!(
        "{},{:?},{},{},{},{},{:.3},{:.3},{:.3},{:.0}",
        capability.backend.label(),
        capability.device.replace(',', ";"),
        capability.software,
        samples.len(),
        options.warmup,
        options.iterations,
        micros(median),
        micros(min),
        micros(max),
        rate,
    );
    Ok(())
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}

trait BackendName {
    fn label(self) -> &'static str;
}

impl BackendName for Backend {
    fn label(self) -> &'static str {
        match self {
            Backend::Scalar => "scalar",
            Backend::Packed => "packed",
            Backend::Gpu => "gpu",
            Backend::Auto => "auto",
        }
    }
}
