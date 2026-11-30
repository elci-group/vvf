// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Constructed planar-parallax evidence, not a real-video or AV1 benchmark.
use std::{fs::OpenOptions, io::Write, path::Path};
use vvf_compiler::{cidm::compile_cidm, compile, CompileOptions};
use vvf_container::cidm::{encode_cidm, parse_cidm};
use vvf_core::{
    cidm::{Camera, CidmScene, Plane},
    Error, Limits, Rgb, Video,
};
use vvf_decoder::cidm::CidmDecoder;

fn texture(width: usize, height: usize, salt: u32) -> Vec<Rgb> {
    (0..width * height)
        .map(|i| {
            let mut n = (i as u32).wrapping_add(salt).wrapping_mul(747796405);
            n = ((n >> ((n >> 28) + 4)) ^ n).wrapping_mul(277803737);
            n = (n >> 22) ^ n;
            [n as u8, (n >> 8) as u8, (n >> 16) as u8]
        })
        .collect()
}

fn save(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(name))?
        .write_all(bytes)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let limits = Limits::default();
    let scene = CidmScene {
        width: 32,
        height: 16,
        timebase_num: 1,
        timebase_den: 24,
        background: [0; 3],
        cameras: (0..16)
            .map(|t| Camera {
                x_q8: t * 256,
                y_q8: 0,
                zoom_q8: 256,
            })
            .collect(),
        planes: vec![
            Plane {
                origin_x: 0,
                origin_y: 0,
                depth_q8: 512,
                width: 48,
                height: 16,
                texture: texture(48, 16, 17),
            },
            Plane {
                origin_x: 12,
                origin_y: 4,
                depth_q8: 256,
                width: 12,
                height: 8,
                texture: texture(12, 8, 91),
            },
        ],
        residuals: vec![],
    };
    // Independent integer oracle: background moves half a pixel per tick,
    // foreground one pixel per tick. No CIDM sampler creates source frames.
    let frames = (0..16usize)
        .map(|t| {
            (0..16usize)
                .flat_map(|y| (0..32usize).map(move |x| (x, y)))
                .map(|(x, y)| {
                    if (4..12).contains(&y) && (12..24).contains(&(x + t)) {
                        scene.planes[1].texture[(y - 4) * 12 + x + t - 12]
                    } else {
                        scene.planes[0].texture[y * 48 + x + t / 2]
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut source = Video {
        width: 32,
        height: 16,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    };
    source.frames[9][350] = [255, 0, 255];
    let mut wrong = scene.clone();
    wrong.planes[1].depth_q8 = 384;
    let reference = vvf_container::encode(
        &compile(
            &source,
            &CompileOptions {
                max_work: limits.max_work,
                ..CompileOptions::default()
            },
            &limits,
        )?,
        &limits,
    )?;
    let outcome = compile_cidm(
        &source,
        &[wrong, scene.clone()],
        0,
        reference.len(),
        &limits,
    )?;
    let bytes = outcome
        .bytes
        .as_ref()
        .ok_or("constructed CIDM candidate was not economical")?;
    let decoder = CidmDecoder::new(parse_cidm(bytes, &limits)?, limits)?;
    assert_eq!(decoder.decode_sequence(0, 16)?, source);
    assert_eq!(outcome.report.selected_hypothesis, Some(1));
    println!("fixture=constructed-planar-parallax frames=16 native_reference_bytes={} cidm_bytes={} residuals={} exact=true selected_depth_q8=256",
        reference.len(), bytes.len(), outcome.report.residual_count);
    for (plane, evidence) in outcome.report.confidence.iter().enumerate() {
        println!(
            "plane={} observations={} matches={} confidence_q16={} max_channel_error={}",
            plane,
            evidence.observations,
            evidence.matches,
            evidence.confidence_q16(),
            evidence.max_channel_error
        );
    }
    if let Some(directory) = std::env::args_os().nth(1) {
        let directory = Path::new(&directory);
        if !directory.is_dir() {
            return Err("output directory must already exist".into());
        }
        save(
            directory,
            "source.rgbv",
            &vvf_verify::source_encode(&source, &limits)?,
        )?;
        save(directory, "seed.vvf", &encode_cidm(&scene, &limits)?)?;
        save(directory, "output.vvf", bytes)?;
    }
    Ok(())
}
