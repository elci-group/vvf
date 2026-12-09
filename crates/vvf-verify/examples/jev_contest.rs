//! Synthetic discovery probe, not production qualification.
//! cargo run --release -p vvf-verify --example jev_contest
use std::time::Instant;
use vvf_compiler::{
    coded::{encode_coded, encode_coded_observed},
    compile,
    contest::heuristic,
    CompileOptions,
};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;

fn main() -> Result<(), Error> {
    let limits = Limits::default();
    let observed_first = std::env::args().any(|a| a == "--observed-first");
    let side = if std::env::args().any(|a| a == "--impact") {
        64
    } else {
        16
    };

    for (source, kind) in [
        ("synthetic-static", 0),
        ("synthetic-fade", 1),
        ("synthetic-noise", 2),
    ] {
        let mut state = 17u32;
        let video = Video {
            width: side,
            height: side,
            timebase_num: 1,
            timebase_den: 30,
            frames: (0..16)
                .map(|t| {
                    (0..side * side)
                        .map(|_| {
                            state ^= state << 13;
                            state ^= state >> 17;
                            state ^= state << 5;
                            match kind {
                                0 => [40, 80, 120],
                                1 => [t * 8; 3],
                                _ => [state as u8, (state >> 8) as u8, (state >> 16) as u8],
                            }
                        })
                        .collect()
                })
                .collect(),
        };
        let started = Instant::now();
        let predicted = heuristic(&video);
        let feature_ns = started.elapsed().as_nanos();
        let started = Instant::now();
        let field = compile(&video, &CompileOptions::default(), &limits)?;
        let compile_ns = started.elapsed().as_nanos();
        let scene = Scene {
            field,
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        };
        let mut outcomes = Vec::with_capacity(3);
        let mut run_observed = || {
            let started = Instant::now();
            let bytes =
                encode_coded_observed(&[&scene], Some(&video), &limits, &mut |o| outcomes.push(o))?;
            Ok::<_, Error>((bytes, started.elapsed().as_nanos()))
        };
        let run_baseline = || {
            let started = Instant::now();
            let bytes = encode_coded(&scene, Some(&video), &limits)?;
            Ok::<_, Error>((bytes, started.elapsed().as_nanos()))
        };
        let ((baseline, baseline_ns), (observed, observed_ns)) = if observed_first {
            let observed = run_observed()?;
            (run_baseline()?, observed)
        } else {
            let baseline = run_baseline()?;
            (baseline, run_observed()?)
        };
        assert_eq!(baseline, observed, "observation changed output");
        let started = Instant::now();
        let decoded = Decoder::new_scene(vvf_container::parse_scene(&observed, &limits)?, limits)?
            .decode_sequence(0, 16)?;
        let decode_ns = started.elapsed().as_nanos();
        assert_eq!(decoded, video, "reconstruction mismatch");
        for outcome in outcomes {
            let bytes = outcome
                .bytes
                .map_or_else(|| "null".into(), |n| n.to_string());
            println!("{{\"schema\":\"vvf.jev.planning/v1\",\"source_programme\":\"{source}\",\"split\":\"development\",\"decision_surface\":\"programme_vs_samples\",\"candidate\":\"{:?}\",\"status\":\"{:?}\",\"bytes\":{bytes},\"planning_ns\":{},\"candidate_exact\":null,\"coverage\":\"all_attempts\",\"heuristic_top1\":\"{predicted:?}\",\"feature_ns\":{feature_ns},\"compile_ns\":{compile_ns},\"baseline_contest_ns\":{baseline_ns},\"observed_contest_ns\":{observed_ns},\"selected_bytes\":{},\"selected_decode_ns\":{decode_ns},\"selected_exact\":true}}", outcome.candidate, outcome.status, outcome.elapsed_ns, observed.len());
        }
    }
    Ok(())
}
