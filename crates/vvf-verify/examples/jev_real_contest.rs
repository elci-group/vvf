//! Independent candidate verification on a bounded packed RGB24 fixture.
//! Arguments: RGB_FILE WIDTH HEIGHT FRAMES
use std::time::Instant;
use vvf_compiler::{coded::encode_coded, compile, contest::heuristic, CompileOptions, GateCosts};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_core::{GateKind, Limits, Scene, Video};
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
    let started = Instant::now();
    let prediction = heuristic(&video);
    let feature_ns = started.elapsed().as_nanos();
    let started = Instant::now();
    let scene = make_scene(compile(&video, &CompileOptions::default(), &limits)?);
    let compile_ns = started.elapsed().as_nanos();
    // Reuse the already constructed exact field; do not scan source samples
    // or serialize any candidate to collect these features.
    let started = Instant::now();
    let mut gates = 0u64;
    let mut coverage = [0u64; 4];
    for gate in scene.field.pixels.iter().flatten() {
        gates += 1;
        let kind = match &gate.kind {
            GateKind::Constant => 0,
            GateKind::Linear { .. } => 1,
            GateKind::Raw { .. } => 2,
            GateKind::PiecewiseLinear { .. } => 3,
        };
        coverage[kind] += u64::from(gate.end - gate.start);
    }
    let field_feature_ns = started.elapsed().as_nanos();
    let field_features = format!(
        "{{\"gates\":{gates},\"constant\":{},\"linear\":{},\"raw\":{},\"piecewise\":{}}}",
        coverage[0], coverage[1], coverage[2], coverage[3]
    );
    let mut winner: Option<Vec<u8>> = None;
    for candidate in ["programme", "replan", "samples"] {
        let started = Instant::now();
        let bytes = match candidate {
            "programme" => encode_programme(&scene, &limits)?,
            "replan" => {
                let options = CompileOptions {
                    gate_costs: GateCosts::GATE_SPARSE,
                    ..CompileOptions::default()
                };
                let replanned = make_scene(compile(&video, &options, &limits)?);
                encode_programme(&replanned, &limits)?
            }
            _ => encode_samples(&video, &limits)?,
        };
        let planning_ns = started.elapsed().as_nanos();
        let started = Instant::now();
        let decoded = Decoder::new_scene(vvf_container::parse_scene(&bytes, &limits)?, limits)?
            .decode_sequence(0, frames as u32)?;
        let decode_ns = started.elapsed().as_nanos();
        if decoded != video {
            return Err("candidate reconstruction mismatch".into());
        }
        drop(decoded);
        println!("{{\"candidate\":\"{candidate}\",\"bytes\":{},\"planning_ns\":{planning_ns},\"decode_ns\":{decode_ns},\"exact\":true,\"feature_ns\":{feature_ns},\"compile_ns\":{compile_ns},\"heuristic\":\"{prediction:?}\",\"field_features\":{field_features},\"field_feature_ns\":{field_feature_ns}}}", bytes.len());
        if winner.as_ref().map_or(true, |w| bytes.len() < w.len()) {
            winner = Some(bytes);
        }
    }
    let conventional = encode_coded(&scene, Some(&video), &limits)?;
    if Some(conventional) != winner {
        return Err("independent contest differs from conventional selection".into());
    }
    Ok(())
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
