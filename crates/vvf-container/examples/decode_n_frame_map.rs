// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Report canonical source-frame origins for a constant suffix-hold-v1 request.
//! decode_n_frame_map FILE OUTPUT_TICK N
use std::{fs::File, io::BufReader};
use vvf_container::{
    coded::{decode_n::retained_frames, key_frames},
    tiled::TiledFile,
};
use vvf_core::{tiled::BrickSource, Error, Limits};

fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let path = args.get(1).ok_or(Error::Invalid("FILE OUTPUT_TICK N"))?;
    let tick = args
        .get(2)
        .and_then(|x| x.parse::<u32>().ok())
        .ok_or(Error::Invalid("output tick"))?;
    let n = args
        .get(3)
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|n| *n <= 64)
        .ok_or(Error::Invalid("decode N"))?;
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let mut file = TiledFile::open(
        BufReader::new(File::open(path).map_err(|e| Error::Io(e.to_string()))?),
        &limits,
    )?;
    let plan = file.plan();
    if tick >= plan.frame_count {
        return Err(Error::Invalid("output tick"));
    }
    let window = tick / plan.window_frames;
    let (start, end) = plan.window(window);
    let local = tick - start;
    println!("tile\tbrick\toutput_frame\tcanonical_frame");
    for tile in 0..plan.tile_count() {
        let brick = window as usize * plan.tile_count() + tile;
        let bytes = file.brick_bytes(brick, &limits)?;
        let origin = match key_frames(&bytes, &limits)? {
            Some(keys) => {
                let i = keys.partition_point(|key| *key <= local) - 1;
                let first = keys[i];
                let last = keys.get(i + 1).copied().unwrap_or(end - start);
                let keep = retained_frames(last - first, n)?;
                start + first + (local - first).min(keep - 1)
            }
            // Programme bricks are decoded exactly by the tiled dN path.
            None => tick,
        };
        println!("{tile}\t{brick}\t{tick}\t{origin}");
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("decode_n_frame_map: {error}");
        std::process::exit(1);
    }
}
