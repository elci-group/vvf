// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Pre-directive measurement for VVF-TD-004 (`vvf_verify::probe`): what the
//! native programme of each source costs as written today, in a compact
//! layout, and entropy-coded with prediction; what a gate registry (CVR) and
//! a lossy programme plus exact residuals (DOC) would cost; and gate-free
//! predictive baselines.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_probe -- SOURCE...
//! ```
//!
//! A `SOURCE` is an RGBV file or a synthetic generator name. Output is one
//! tab-separated `source metric value` line per measurement; sizes are bytes.
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;
use vvf_verify::probe::{
    layout_floor_bytes, programme_bytes, registry, residual_bytes, v1_schedule_bytes, video_bytes,
    PREDICTORS,
};
use vvf_verify::{source_read, synthetic};

fn load(source: &str, limits: &Limits) -> Result<Video, Error> {
    if std::path::Path::new(source).exists() {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        source_read(&mut std::io::BufReader::new(file), limits)
    } else {
        synthetic(source)
    }
}

fn compile(video: &Video, max_error: u8, limits: &Limits) -> Result<(Scene, usize, Video), Error> {
    let mut options = native_options(&SceneCompileOptions::default());
    options.pixels.max_work = limits.max_work;
    options.pixels.max_error = max_error;
    let scene = compile_scene(video, &options, limits)?;
    let encoding = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let container = encode_scene(&scene, &encoding, limits)?.len();
    let recon = Decoder::new_scene(scene.clone(), *limits)?
        .decode_sequence(0, video.frames.len() as u32)?;
    Ok((scene, container, recon))
}

fn best_programme(scene: &Scene, recon: &Video) -> (f64, &'static str) {
    PREDICTORS
        .iter()
        .map(|&p| {
            let name = match p {
                vvf_verify::probe::Predictor::Spatial => "spatial",
                vvf_verify::probe::Predictor::Temporal => "temporal",
                vvf_verify::probe::Predictor::SpatioTemporal => "spatiotemporal",
            };
            (programme_bytes(&scene.field, recon, p), name)
        })
        .fold((f64::INFINITY, ""), |best, next| {
            if next.0 < best.0 {
                next
            } else {
                best
            }
        })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let limits = Limits {
        max_work: 100_000_000_000,
        max_output_bytes: 4 << 30,
        max_file_bytes: 4 << 30,
        ..Limits::default()
    };
    for source in std::env::args().skip(1) {
        let video = load(&source, &limits)?;
        let name = std::path::Path::new(&source)
            .file_stem()
            .map_or(source.clone(), |stem| stem.to_string_lossy().into_owned());
        let print = |metric: &str, value: f64| println!("{name}\t{metric}\t{value:.0}");
        let samples = video.frames.len() * video.frames[0].len();
        print("raw_bytes", (samples * 3) as f64);
        let (scene, container, recon) = compile(&video, 0, &limits)?;
        if recon.frames != video.frames || scene.modulation.is_some() || !scene.motion.is_empty() {
            return Err("lossless native programme does not reconstruct the source".into());
        }
        let programme = &scene.field;
        print("vvf_container_bytes", container as f64);
        print("v1_schedule_bytes", v1_schedule_bytes(programme));
        print("layout_floor_bytes", layout_floor_bytes(programme));
        for (predictor, label) in PREDICTORS
            .iter()
            .zip(["spatial", "temporal", "spatiotemporal"])
        {
            print(
                &format!("programme_coded_{label}_bytes"),
                programme_bytes(programme, &video, *predictor),
            );
        }
        let stats = registry(programme);
        print("gates", stats.gates as f64);
        print("unique_references", stats.unique_references as f64);
        print("unique_definitions", stats.unique_definitions as f64);
        println!("{name}\ttop_360_coverage\t{:.4}", stats.top_360_coverage);
        println!("{name}\tsame_as_left\t{:.4}", stats.same_as_left);
        println!("{name}\tsame_as_up\t{:.4}", stats.same_as_up);
        print("cvr_registry_bytes", stats.registry_bytes);
        print("cvr_registry_copy_bytes", stats.registry_copy_bytes);
        for (predictor, label) in PREDICTORS
            .iter()
            .zip(["spatial", "temporal", "spatiotemporal"])
        {
            print(
                &format!("gate_free_{label}_bytes"),
                video_bytes(&video, *predictor),
            );
        }
        drop(scene);
        for bound in [1u8, 2, 4, 8, 16] {
            let (lossy, lossy_container, lossy_recon) = compile(&video, bound, &limits)?;
            let (coded, predictor) = best_programme(&lossy, &lossy_recon);
            let residuals = residual_bytes(&video, &lossy_recon, bound);
            print(
                &format!("doc_e{bound}_lossy_container_bytes"),
                lossy_container as f64,
            );
            print(
                &format!("doc_e{bound}_gates"),
                lossy.field.pixels.iter().map(Vec::len).sum::<usize>() as f64,
            );
            println!("{name}\tdoc_e{bound}_programme_predictor\t{predictor}");
            print(&format!("doc_e{bound}_programme_coded_bytes"), coded);
            print(&format!("doc_e{bound}_residual_bytes"), residuals);
            print(&format!("doc_e{bound}_total_bytes"), coded + residuals);
        }
    }
    Ok(())
}
