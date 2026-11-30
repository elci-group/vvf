//! DX-0 local boundary probe. No network or speedup claim.
use std::{io::Cursor, time::Instant};
use vvf_compiler::{
    tiled::{compile_brick, encode_tiled, tile_video, verify_brick},
    SceneCompileOptions,
};
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_core::{tiled::TilePlan, Limits};
use vvf_decoder::tiled::TiledDecoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let limits = Limits::default();
    println!("fixture\tbricks\tbytes\tserial_us\treverse_compile_us\tmerge_us\tdecode_us\texact\tcanonical_equal");
    for name in ["static", "cut", "noise", "moving", "illumination"] {
        let video = vvf_verify::synthetic(name)?;
        let plan = TilePlan::new(
            video.width,
            video.height,
            video.frames.len() as u32,
            video.width.div_ceil(2),
            video.height.div_ceil(2),
            (video.frames.len() as u32).div_ceil(2),
            &limits,
        )?;
        let options = SceneCompileOptions::default();
        let started = Instant::now();
        let baseline = encode_tiled(&video, &plan, &options, &limits)?;
        let serial_us = started.elapsed().as_micros();
        let started = Instant::now();
        // Deliberately retain all results in this small fixture probe. A remote
        // coordinator needs a bounded spill/reorder store, not this Vec.
        let mut results = vec![Vec::new(); plan.brick_count()];
        for id in (0..plan.brick_count()).rev() {
            let (tile, window) = plan.brick(id);
            let (start, end) = plan.window(window);
            let samples = tile_video(
                &video.frames[start as usize..end as usize],
                video.width,
                plan.tile(tile),
                video.timebase_num,
                video.timebase_den,
                &limits,
            )?;
            let bytes = compile_brick(&samples, &options, &limits)?;
            verify_brick(&bytes, &samples, 0, &limits)?;
            results[id] = bytes;
        }
        let reverse_us = started.elapsed().as_micros();
        let started = Instant::now();
        let mut writer = TiledWriter::new(
            Vec::new(),
            plan,
            video.timebase_num,
            video.timebase_den,
            &limits,
        )?;
        for bytes in results {
            writer.append_brick(&bytes)?;
        }
        let reordered = writer.finish()?;
        let merge_us = started.elapsed().as_micros();
        let started = Instant::now();
        let source = TiledFile::open(Cursor::new(&reordered), &limits)?;
        let decoded = TiledDecoder::new(source, limits)?.decode_sequence(0, plan.frame_count)?;
        let decode_us = started.elapsed().as_micros();
        let exact = decoded.frames == video.frames;
        let canonical_equal = baseline == reordered;
        if !exact || !canonical_equal {
            return Err("DX-0 boundary probe failed".into());
        }
        println!("{name}\t{}\t{}\t{serial_us}\t{reverse_us}\t{merge_us}\t{decode_us}\t{exact}\t{canonical_equal}", plan.brick_count(), baseline.len());
    }
    Ok(())
}
