// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Pre-implementation measurement for VVF-SSP-001 (`vvf_verify::ssp_probe`).
//!
//! ```text
//! # 1. Shots and Tier 0 candidates from raw RGB24 thumbnails
//! cargo run --release -p vvf-verify --example ssp_probe -- plan THUMBS W H > plan.tsv
//! # 2. Exact coded costs, streaming an RGBV source on stdin
//! ffmpeg ... | cargo run --release -p vvf-verify --example ssp_probe -- cost plan.tsv
//! ```
//!
//! `plan` prints `shot S START END`, `prev S DISTANCE` (thumbnail distance
//! from a shot's first frame to the frame before it) and `cand S FRAME SHOT
//! DISTANCE GAP` lines. `cost` codes every shot in windows of at most
//! `CHUNK` frames with the version 13 samples coder, each window primed with
//! the frame before it, so the sum is what samples mode spends today. At every
//! shot start it also codes the first frame three ways: from the previous
//! frame (today), with no reference (intra), and from each candidate. A
//! frame's cost from a reference `R` is `|code(R, F)| - |code(R)|`. `est`
//! lines add model estimates for the same pairs: intra, reference-only and a
//! block-switched predictor (`ssp_probe::switched_bytes`).
//!
//! `motion` reads an RGBV of frame pairs (target, reference, target, ...) and
//! prints, per pair, the block-switched estimate without and with ±`RANGE`
//! block motion compensation of the reference (vector cost included).
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Read, Write};
use vvf_container::coded::encode_samples;
use vvf_core::{Limits, Rgb, Video};
use vvf_verify::ssp_probe::{candidates, compensate, detect_cuts, mad, shots, switched_bytes};

const FPS: usize = 24;
const CHUNK: usize = 240;
/// Block size of the switched-predictor estimate.
const BLOCK: usize = 16;
/// Motion search range in pixels for `motion`.
const RANGE: i32 = 16;
/// Directive §14 candidate horizons: streaming 5 s, balanced 120 s, archival.
const HORIZONS: [usize; 3] = [5 * FPS, 120 * FPS, usize::MAX];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("plan") if args.len() == 4 => plan(&args[1], &args[2], &args[3]),
        Some("cost") if args.len() == 2 => cost(&args[1]),
        Some("motion") if args.len() == 1 => motion(),
        _ => Err("usage: ssp_probe plan THUMBS W H | cost PLAN < RGBV | motion < RGBV".into()),
    };
    if let Err(e) = result {
        eprintln!("ssp_probe: {e}");
        std::process::exit(1);
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn plan(path: &str, w: &str, h: &str) -> Res<()> {
    let frame_bytes = w.parse::<usize>()? * h.parse::<usize>()? * 3;
    let data = std::fs::read(path)?;
    let thumbs: Vec<&[u8]> = data.chunks_exact(frame_bytes).collect();
    let mut diffs = vec![0.0; thumbs.len()];
    for t in 1..thumbs.len() {
        diffs[t] = mad(thumbs[t - 1], thumbs[t]);
    }
    let cuts = detect_cuts(&diffs, 12.0, 3.0, 6, 3);
    let shots = shots(&cuts, thumbs.len());
    let found = candidates(&thumbs, &shots, &HORIZONS, 2, 6);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    writeln!(out, "frames\t{}", thumbs.len())?;
    for (s, &(start, end)) in shots.iter().enumerate() {
        writeln!(out, "shot\t{s}\t{start}\t{end}")?;
        if s > 0 {
            writeln!(out, "prev\t{s}\t{:.3}", diffs[start])?;
        }
        for c in &found[s] {
            writeln!(
                out,
                "cand\t{s}\t{}\t{}\t{:.3}\t{}",
                c.frame,
                c.shot,
                c.distance,
                start - c.frame
            )?;
        }
    }
    Ok(())
}

fn coded(frames: &[&[Rgb]], width: u32, height: u32, limits: &Limits) -> Res<usize> {
    let video = Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: FPS as u32,
        frames: frames.iter().map(|f| f.to_vec()).collect(),
    };
    Ok(encode_samples(&video, limits)?.len())
}

fn read_u32(input: &mut impl Read) -> Res<u32> {
    let mut b = [0; 4];
    input.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn cost(plan_path: &str) -> Res<()> {
    // Plan: shot starts and candidate reference frames per shot.
    let mut starts: BTreeMap<usize, usize> = BTreeMap::new();
    let mut refs: HashMap<usize, Vec<usize>> = HashMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(plan_path)?).lines() {
        let line = line?;
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "shot" => {
                starts.insert(f[2].parse()?, f[1].parse()?);
            }
            "cand" => refs.entry(f[1].parse()?).or_default().push(f[2].parse()?),
            _ => {}
        }
    }
    // Last use of each retained reference frame, so it can be released.
    let mut last_use: HashMap<usize, usize> = HashMap::new();
    for (&start, &s) in &starts {
        for &r in refs.get(&s).map_or(&[][..], Vec::as_slice) {
            let e = last_use.entry(r).or_insert(start);
            *e = (*e).max(start);
        }
    }

    let stdin = std::io::stdin();
    let mut input = std::io::BufReader::with_capacity(1 << 22, stdin.lock());
    let mut magic = [0; 4];
    input.read_exact(&mut magic)?;
    if &magic != b"RGBV" {
        return Err("stdin is not RGBV".into());
    }
    let (width, height) = (read_u32(&mut input)?, read_u32(&mut input)?);
    let (_, _, frames) = (
        read_u32(&mut input)?,
        read_u32(&mut input)?,
        read_u32(&mut input)? as usize,
    );
    let pixels = width as usize * height as usize;
    let limits = Limits::default();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    writeln!(out, "size\t{width}\t{height}\t{frames}")?;

    let mut retained: HashMap<usize, Vec<Rgb>> = HashMap::new();
    let mut previous: Option<Vec<Rgb>> = None;
    let mut chunk_prev: Option<Vec<Rgb>> = None;
    let mut chunk: Vec<Vec<Rgb>> = Vec::new();
    let (mut chunk_start, mut shot) = (0usize, 0usize);
    let mut raw = vec![0u8; pixels * 3];
    let flush = |chunk_prev: &Option<Vec<Rgb>>,
                 chunk: &mut Vec<Vec<Rgb>>,
                 shot: usize,
                 chunk_start: usize,
                 out: &mut dyn Write|
     -> Res<()> {
        if chunk.is_empty() {
            return Ok(());
        }
        let mut list: Vec<&[Rgb]> = Vec::with_capacity(chunk.len() + 1);
        let base = match chunk_prev {
            Some(p) => {
                list.push(p);
                coded(&[p], width, height, &limits)?
            }
            None => 0,
        };
        list.extend(chunk.iter().map(Vec::as_slice));
        let bytes = coded(&list, width, height, &limits)? - base;
        writeln!(
            out,
            "chunk\t{shot}\t{chunk_start}\t{}\t{bytes}",
            chunk.len()
        )?;
        chunk.clear();
        Ok(())
    };

    for t in 0..frames {
        input.read_exact(&mut raw)?;
        let frame: Vec<Rgb> = raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        let new_shot = starts.get(&t).copied();
        if new_shot.is_some() || chunk.len() == CHUNK {
            flush(&chunk_prev, &mut chunk, shot, chunk_start, &mut out)?;
            chunk_prev.clone_from(&previous);
            chunk_start = t;
        }
        if let Some(s) = new_shot {
            shot = s;
            if let Some(p) = &previous {
                let intra = coded(&[&frame], width, height, &limits)?;
                let today = coded(&[p, &frame], width, height, &limits)?
                    - coded(&[p], width, height, &limits)?;
                writeln!(out, "start\t{s}\t{t}\t{today}\t{intra}")?;
                let e = switched_bytes(p, &frame, width, height, BLOCK);
                writeln!(
                    out,
                    "est\t{s}\tprev\t{:.0}\t{:.0}\t{:.0}\t{:.3}",
                    e.intra, e.reference, e.switched, e.reference_blocks
                )?;
                for &r in refs.get(&s).map_or(&[][..], Vec::as_slice) {
                    let reference = retained.get(&r).ok_or("reference not retained")?;
                    let bytes = coded(&[reference, &frame], width, height, &limits)?
                        - coded(&[reference], width, height, &limits)?;
                    writeln!(out, "ref\t{s}\t{r}\t{bytes}")?;
                    let e = switched_bytes(reference, &frame, width, height, BLOCK);
                    writeln!(
                        out,
                        "est\t{s}\t{r}\t{:.0}\t{:.0}\t{:.0}\t{:.3}",
                        e.intra, e.reference, e.switched, e.reference_blocks
                    )?;
                }
                retained.retain(|f, _| last_use.get(f).is_some_and(|&u| u > t));
            }
        }
        if last_use.contains_key(&t) {
            retained.insert(t, frame.clone());
        }
        chunk.push(frame.clone());
        previous = Some(frame);
        if t % 2400 == 0 {
            out.flush()?;
            eprintln!("frame {t}/{frames}, retained {}", retained.len());
        }
    }
    flush(&chunk_prev, &mut chunk, shot, chunk_start, &mut out)?;
    Ok(())
}

fn motion() -> Res<()> {
    let stdin = std::io::stdin();
    let mut input = std::io::BufReader::new(stdin.lock());
    let mut magic = [0; 4];
    input.read_exact(&mut magic)?;
    if &magic != b"RGBV" {
        return Err("stdin is not RGBV".into());
    }
    let (width, height) = (read_u32(&mut input)?, read_u32(&mut input)?);
    let (_, _, frames) = (
        read_u32(&mut input)?,
        read_u32(&mut input)?,
        read_u32(&mut input)? as usize,
    );
    let mut raw = vec![0u8; width as usize * height as usize * 3];
    let mut read = |input: &mut dyn Read| -> Res<Vec<Rgb>> {
        input.read_exact(&mut raw)?;
        Ok(raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect())
    };
    println!("pair\tintra\tswitched\tswitched_mc\tvector_bytes\tref_blocks_mc");
    for pair in 0..frames / 2 {
        let target = read(&mut input)?;
        let reference = read(&mut input)?;
        let plain = switched_bytes(&reference, &target, width, height, BLOCK);
        let (moved, vector_bytes) = compensate(&reference, &target, width, height, BLOCK, RANGE);
        let mc = switched_bytes(&moved, &target, width, height, BLOCK);
        println!(
            "{pair}\t{:.0}\t{:.0}\t{:.0}\t{vector_bytes:.0}\t{:.3}",
            plain.intra,
            plain.switched,
            mc.switched + vector_bytes,
            mc.reference_blocks
        );
    }
    Ok(())
}
