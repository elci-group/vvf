//! Exact incumbent-bound sample encoding experiment.
//! Arguments: RGB_FILE WIDTH HEIGHT FRAMES
use std::time::Instant;
use vvf_compiler::{compile, CompileOptions, GateCosts};
use vvf_container::coded::{encode_programme, encode_samples, encode_samples_below};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 5 {
        return Err("expected RGB_FILE WIDTH HEIGHT FRAMES".into());
    }
    let width: u32 = args[2].parse()?;
    let height: u32 = args[3].parse()?;
    let frames: usize = args[4].parse()?;
    let count = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(frames))
        .and_then(|v| v.checked_mul(3))
        .ok_or("size overflow")?;
    if count == 0 || count > 64 * 1024 * 1024 {
        return Err("fixture must be 1..64 MiB".into());
    }
    let mut file = std::fs::File::open(&args[1])?;
    let mut raw = vec![0; count];
    use std::io::Read;
    file.read_exact(&mut raw)?;
    let mut tail = [0];
    if file.read(&mut tail)? != 0 {
        return Err("unexpected trailing RGB data".into());
    }
    let video = Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 30,
        frames: raw
            .chunks_exact(width as usize * height as usize * 3)
            .map(|f| f.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect())
            .collect(),
    };
    drop(raw);
    let limits = Limits::default();
    let scene = make_scene(compile(&video, &CompileOptions::default(), &limits)?);
    let mut incumbent = encode_programme(&scene, &limits)?;
    let options = CompileOptions {
        gate_costs: GateCosts::GATE_SPARSE,
        ..CompileOptions::default()
    };
    let replan = encode_programme(&make_scene(compile(&video, &options, &limits)?), &limits)?;
    if replan.len() < incumbent.len() {
        incumbent = replan;
    }
    let bound = incumbent.len();
    // Equal warm-up for both paths; no model inference or heuristic is used.
    encode_samples(&video, &limits)?;
    encode_samples_below(&video, bound, &limits)?;
    for repeat in 0..6 {
        let ((reference, reference_ns), (attempt, bounded_ns)) = if repeat % 2 == 0 {
            let a = timed(|| encode_samples(&video, &limits))?;
            (a, timed(|| encode_samples_below(&video, bound, &limits))?)
        } else {
            let b = timed(|| encode_samples_below(&video, bound, &limits))?;
            (timed(|| encode_samples(&video, &limits))?, b)
        };
        let pruned = attempt.bytes.is_none();
        if let Some(bytes) = &attempt.bytes {
            assert_eq!(bytes, &reference);
            assert!(bytes.len() < bound);
        } else {
            assert!(reference.len() >= bound);
            assert!(attempt.proven_min_bytes >= bound);
            assert!(attempt.proven_min_bytes <= reference.len());
        }
        let selected = if reference.len() < bound {
            &reference
        } else {
            &incumbent
        };
        let bounded_selected = attempt.bytes.as_ref().unwrap_or(&incumbent);
        assert_eq!(selected, bounded_selected);
        let decoded = Decoder::new_scene(
            vvf_container::parse_scene(bounded_selected, &limits)?,
            limits,
        )?
        .decode_sequence(0, frames as u32)?;
        assert_eq!(decoded, video);
        println!("{{\"repeat\":{repeat},\"bounded_first\":{},\"reference_ns\":{reference_ns},\"bounded_ns\":{bounded_ns},\"incumbent_bytes\":{bound},\"samples_bytes\":{},\"selected_bytes\":{},\"mathematically_pruned\":{pruned},\"frames_encoded\":{},\"proven_min_bytes\":{},\"exact\":true,\"byte_identical\":true}}", repeat%2==1,reference.len(),selected.len(),attempt.frames_encoded,attempt.proven_min_bytes);
    }
    Ok(())
}
fn timed<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<(T, u128), Error> {
    let started = Instant::now();
    let result = f()?;
    Ok((result, started.elapsed().as_nanos()))
}
fn make_scene(field: vvf_core::Programme) -> Scene {
    Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}
