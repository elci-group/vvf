//! `weft`: inspection, comparison and verification over VVF tiled files.
//!
//! Paths compared (directive §32): A = VVF's per-pixel decoder, as it was
//! before WEFT (`Decoder::new_scene(..).with_carry(false)` +
//! `decode_sequence`); B = WEFT-REF on the lifted programme; C = WEFT-CPU on
//! the optimised, lowered programme; D = VVF's default path, frame carry
//! streamed as the tiled decoder runs every programme brick
//! (`Decoder::stream_sequence`, VVF-WEFT-001 §8). Every timed path includes
//! its own preparation: A and D validate and build their block plan, B and C
//! lift (which runs VVF's validation), C also runs its passes, re-validation
//! and lowering.
#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use vvf_container::coded::{coded_mode, is_samples_mode};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{GateKind, Rgb, Scene};
use vvf_weft::passes::PassSet;
use vvf_weft::{cpu, lift, reference, text, Limits};

const USAGE: &str = "usage:
  weft census FILE...                       brick kinds, sizes and gate mix
  weft compare FILE [--runs N] [--bricks N] [--without PASSES] [--no-ref] [--no-pipeline] [--json]
                                            time paths A/B/C on programme bricks, check equality
  weft samples FILE [--bricks N]            serial decode time of the samples bricks (unchanged by WEFT)
  weft verify FILE [--programme-only]       SHA-256 of every brick's frames, paths A, C and D
  weft lift FILE --brick K [--optimise] [--without PASSES]   print WEFT-S for one brick
  weft validate FILE.weft                   parse, validate and report a WEFT-S programme
passes: canonicalise, split-piecewise, merge-spans, merge-rows, merge-rects, all";

const MAX_OUT: usize = 1 << 31;

type Tiled = TiledFile<BufReader<File>>;

fn open(path: &str) -> Result<Tiled, String> {
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    TiledFile::open(BufReader::new(file), &vvf_limits())
        .map_err(|e| format!("{path}: {e} (tiled files only)"))
}

fn vvf_limits() -> vvf_core::Limits {
    vvf_core::Limits {
        max_output_bytes: 1 << 30,
        max_work: 4_000_000_000,
        ..vvf_core::Limits::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Samples,
    Programme,
    Native,
}

fn kind(bytes: &[u8]) -> Kind {
    match coded_mode(bytes) {
        Some(m) if is_samples_mode(m) => Kind::Samples,
        Some(_) => Kind::Programme,
        None => Kind::Native,
    }
}

struct Args {
    rest: Vec<String>,
}

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let before = self.rest.len();
        self.rest.retain(|a| a != name);
        before != self.rest.len()
    }
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        match self.rest.iter().position(|a| a == name) {
            None => Ok(None),
            Some(i) if i + 1 < self.rest.len() => {
                let v = self.rest.remove(i + 1);
                self.rest.remove(i);
                Ok(Some(v))
            }
            Some(_) => Err(format!("{name} needs a value")),
        }
    }
    fn number(&mut self, name: &str) -> Result<Option<usize>, String> {
        self.value(name)?
            .map(|v| v.parse().map_err(|_| format!("{name}: not a number")))
            .transpose()
    }
    fn passes(&mut self) -> Result<PassSet, String> {
        Ok(match self.value("--without")? {
            Some(v) => PassSet::without(&v)?,
            None => PassSet::ALL,
        })
    }
}

fn main() -> ExitCode {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let command = argv.remove(0);
    let mut args = Args { rest: argv };
    let result = match command.as_str() {
        "census" => census(&args.rest),
        "compare" => compare(&mut args),
        "samples" => samples(&mut args),
        "verify" => verify(&mut args),
        "lift" => lift_cmd(&mut args),
        "validate" => validate_cmd(&args.rest),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("weft: {e}");
            ExitCode::FAILURE
        }
    }
}

fn census(files: &[String]) -> Result<(), String> {
    println!("file\tbricks\tsamples\tprogramme\tnative\tfield_only\tscene_transforms\tsamples_bytes\tprogramme_bytes\tprog_pixels\tprog_frames\tgates\tconstant\tlinear\tpiecewise\traw\traw_samples\tconstant_pixel_ticks_pct");
    for path in files {
        let mut f = open(path)?;
        let plan = f.plan();
        let mut c = [0usize; 3];
        let (mut field_only, mut transforms) = (0usize, 0usize);
        let (mut sb, mut pb) = (0u64, 0u64);
        let (mut pixels, mut frames_sum, mut gates) = (0usize, 0usize, 0usize);
        let mut kinds = [0usize; 4];
        let (mut raw_samples, mut constant_ticks, mut all_ticks) = (0usize, 0u64, 0u64);
        for brick in 0..plan.brick_count() {
            let bytes = f
                .brick_bytes(brick, &vvf_limits())
                .map_err(|e| e.to_string())?;
            let k = kind(&bytes);
            if k == Kind::Samples {
                c[0] += 1;
                sb += bytes.len() as u64;
                continue;
            }
            c[if k == Kind::Programme { 1 } else { 2 }] += 1;
            pb += bytes.len() as u64;
            let scene = f
                .load_brick(brick, &vvf_limits())
                .map_err(|e| e.to_string())?;
            if scene.is_field_only() {
                field_only += 1;
            } else {
                transforms += 1;
            }
            let field = &scene.field;
            pixels += field.pixels.len();
            frames_sum += field.frame_count as usize;
            for g in field.pixels.iter().flatten() {
                gates += 1;
                let len = u64::from(g.end - g.start);
                all_ticks += len;
                match &g.kind {
                    GateKind::Constant => {
                        kinds[0] += 1;
                        constant_ticks += len;
                    }
                    GateKind::Linear { .. } => kinds[1] += 1,
                    GateKind::PiecewiseLinear { .. } => kinds[2] += 1,
                    GateKind::Raw { samples } => {
                        kinds[3] += 1;
                        raw_samples += samples.len();
                    }
                }
            }
        }
        let pct = if all_ticks == 0 {
            0.0
        } else {
            100.0 * constant_ticks as f64 / all_ticks as f64
        };
        println!(
            "{path}\t{}\t{}\t{}\t{}\t{field_only}\t{transforms}\t{sb}\t{pb}\t{pixels}\t{frames_sum}\t{gates}\t{}\t{}\t{}\t{}\t{raw_samples}\t{pct:.1}",
            plan.brick_count(), c[0], c[1], c[2], kinds[0], kinds[1], kinds[2], kinds[3]
        );
    }
    Ok(())
}

fn median(v: &mut [Duration]) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn path_a(scene: Scene, frames: u32) -> Result<Vec<Vec<Rgb>>, String> {
    let decoder = vvf_decoder::Decoder::new_scene(scene, vvf_limits())
        .map_err(|e| e.to_string())?
        .with_carry(false);
    Ok(decoder
        .decode_sequence(0, frames)
        .map_err(|e| e.to_string())?
        .frames)
}

/// VVF's default path for a programme brick; also says whether carry ran.
fn path_d(scene: Scene, frames: u32) -> Result<(Vec<Vec<Rgb>>, bool), String> {
    let decoder =
        vvf_decoder::Decoder::new_scene(scene, vvf_limits()).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(frames as usize);
    let path = decoder
        .stream_sequence(0, frames, |_, frame| {
            out.push(frame.to_vec());
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    Ok((out, path == vvf_decoder::SequencePath::Carry))
}

/// Frames, stats, compile report, execute time.
type PipelineRun = (
    Vec<Vec<Rgb>>,
    cpu::CpuStats,
    vvf_weft::CompileReport,
    Duration,
);
/// Frames, stats, compile time, execute time, actions, plan bytes.
type FusedRun = (
    Vec<Vec<Rgb>>,
    cpu::CpuStats,
    Duration,
    Duration,
    usize,
    usize,
);

fn path_b(scene: &Scene, frames: u32) -> Result<(Vec<Vec<Rgb>>, reference::RefStats), String> {
    let lifted =
        lift::lift_scene(scene, &vvf_limits(), &Limits::default()).map_err(|e| e.to_string())?;
    reference::execute(&lifted, 0, frames, MAX_OUT).map_err(|e| e.to_string())
}

fn path_c(scene: &Scene, frames: u32, set: PassSet) -> Result<PipelineRun, String> {
    let (plan, report) = vvf_weft::compile_scene(scene, &vvf_limits(), &Limits::default(), set)
        .map_err(|e| e.to_string())?;
    let t = Instant::now();
    let (out, stats) = cpu::execute(&plan, 0, frames, MAX_OUT).map_err(|e| e.to_string())?;
    Ok((out, stats, report, t.elapsed()))
}

fn path_fused(scene: Scene, frames: u32) -> Result<FusedRun, String> {
    let t = Instant::now();
    let plan = vvf_weft::compile_scene_direct(scene, &vvf_limits()).map_err(|e| e.to_string())?;
    let compile = t.elapsed();
    let t = Instant::now();
    let (out, stats) = cpu::execute(&plan, 0, frames, MAX_OUT).map_err(|e| e.to_string())?;
    Ok((
        out,
        stats,
        compile,
        t.elapsed(),
        plan.actions(),
        plan.bytes(),
    ))
}

/// Path D, timed (validation included, as A's is), checked against A on run 0.
fn time_d(
    scene: &Scene,
    frames: u32,
    run: usize,
    brick: usize,
    a: &[Vec<Rgb>],
    t: &mut Totals,
    td: &mut Vec<Duration>,
) -> Result<(), String> {
    let clone = scene.clone();
    let s = Instant::now();
    let (d, carried) = path_d(clone, frames)?;
    td.push(s.elapsed());
    if run == 0 {
        t.d_carried += usize::from(carried);
        if d != a {
            t.mismatches += 1;
            eprintln!("brick {brick}: path D differs from path A");
        }
    }
    Ok(())
}

#[derive(Default)]
struct Totals {
    d: Duration,
    /// Bricks path D reconstructed by frame carry (the rest per frame).
    d_carried: usize,
    f: Duration,
    f_compile: Duration,
    f_exec: Duration,
    f_actions: usize,
    f_dispatch: u64,
    f_plan_bytes: usize,
    carries: u64,
    bricks: usize,
    skipped: usize,
    pixel_ticks: u64,
    gates: usize,
    parse: Duration,
    a: Duration,
    b: Duration,
    c: Duration,
    c_compile: Duration,
    c_exec: Duration,
    lifted: usize,
    optimised: usize,
    actions: usize,
    b_dispatch: u64,
    c_dispatch: u64,
    c_writes: u64,
    plan_bytes: usize,
    peak_state: usize,
    scene_bytes: usize,
    mismatches: usize,
    pass_rwus: Vec<(&'static str, usize, Duration)>,
}

/// Bytes VVF holds for a field programme (heap payloads + headers), for the
/// memory comparison with the WEFT-E plan.
fn scene_bytes(scene: &Scene) -> usize {
    let mut b = scene.field.pixels.len() * std::mem::size_of::<Vec<vvf_core::Gate>>();
    for g in scene.field.pixels.iter().flatten() {
        b += std::mem::size_of::<vvf_core::Gate>();
        b += match &g.kind {
            GateKind::PiecewiseLinear { knots } => knots.len() * 7,
            GateKind::Raw { samples } => samples.len() * 3,
            _ => 0,
        };
    }
    b
}

fn compare(args: &mut Args) -> Result<(), String> {
    let runs = args.number("--runs")?.unwrap_or(5).max(1);
    let limit = args.number("--bricks")?;
    let set = args.passes()?;
    let no_ref = args.flag("--no-ref");
    let no_pipe = args.flag("--no-pipeline");
    let json = args.flag("--json");
    let path = args.rest.first().ok_or("compare needs a file")?.clone();
    let mut f = open(&path)?;
    let plan = f.plan();
    let mut t = Totals::default();
    for brick in 0..plan.brick_count() {
        if limit.is_some_and(|n| t.bricks >= n) {
            break;
        }
        let bytes = f
            .brick_bytes(brick, &vvf_limits())
            .map_err(|e| e.to_string())?;
        if kind(&bytes) == Kind::Samples {
            continue;
        }
        let start = Instant::now();
        let scene = f
            .load_brick(brick, &vvf_limits())
            .map_err(|e| e.to_string())?;
        t.parse += start.elapsed();
        if !scene.is_field_only() {
            t.skipped += 1;
            continue;
        }
        t.bricks += 1;
        let frames = scene.field.frame_count;
        t.pixel_ticks += scene.field.pixels.len() as u64 * u64::from(frames);
        t.gates += scene.field.pixels.iter().map(Vec::len).sum::<usize>();
        t.scene_bytes = t.scene_bytes.max(scene_bytes(&scene));
        let (mut ta, mut tb, mut tc, mut tcc, mut tce) = (vec![], vec![], vec![], vec![], vec![]);
        let (mut tf, mut tfc, mut tfe) = (vec![], vec![], vec![]);
        let mut td: Vec<Duration> = vec![];
        for run in 0..runs {
            // Interleaved: A, B, C within each run.
            let clone = scene.clone();
            let s = Instant::now();
            let a = path_a(clone, frames)?;
            ta.push(s.elapsed());
            if !no_ref {
                let s = Instant::now();
                let (b, stats) = path_b(&scene, frames)?;
                tb.push(s.elapsed());
                if run == 0 {
                    t.b_dispatch += stats.dispatches;
                    if b != a {
                        t.mismatches += 1;
                        eprintln!("brick {brick}: path B differs from path A");
                    }
                }
            }
            // Path D alternates before/after C so neither gets a systematic cache advantage.
            if run % 2 == 0 {
                time_d(&scene, frames, run, brick, &a, &mut t, &mut td)?;
            }
            let clone = scene.clone();
            let s = Instant::now();
            let (fused, fstats, fcompile, fexec, factions, fbytes) = path_fused(clone, frames)?;
            tf.push(s.elapsed());
            tfc.push(fcompile);
            tfe.push(fexec);
            if run == 0 {
                if fused != a {
                    t.mismatches += 1;
                    eprintln!("brick {brick}: fused path C differs from path A");
                }
                t.f_actions += factions;
                t.f_dispatch += fstats.dispatches + fstats.carries;
                t.carries += fstats.carries;
                t.f_plan_bytes = t.f_plan_bytes.max(fbytes);
            }
            drop(fused);
            if run % 2 == 1 {
                time_d(&scene, frames, run, brick, &a, &mut t, &mut td)?;
            }
            if no_pipe {
                continue;
            }
            let s = Instant::now();
            let (c, stats, report, exec) = path_c(&scene, frames, set)?;
            tc.push(s.elapsed());
            tcc.push(report.total());
            tce.push(exec);
            if run == 0 {
                if c != a {
                    t.mismatches += 1;
                    eprintln!("brick {brick}: path C differs from path A");
                }
                t.lifted += report.lifted_rwus;
                t.optimised += report.optimised_rwus;
                t.actions += report.actions;
                t.c_dispatch += stats.dispatches + stats.carries;
                t.c_writes += stats.pixel_writes;
                t.plan_bytes = t.plan_bytes.max(report.plan_bytes);
                t.peak_state = t.peak_state.max(stats.peak_state_bytes);
                if t.pass_rwus.is_empty() {
                    t.pass_rwus = report
                        .passes
                        .steps
                        .iter()
                        .map(|s| (s.0, 0, Duration::ZERO))
                        .collect();
                }
                for (acc, step) in t.pass_rwus.iter_mut().zip(&report.passes.steps) {
                    acc.1 += step.1;
                    acc.2 += step.2;
                }
            }
        }
        t.a += median(&mut ta);
        if !no_ref {
            t.b += median(&mut tb);
        }
        t.f += median(&mut tf);
        t.d += median(&mut td);
        t.f_compile += median(&mut tfc);
        t.f_exec += median(&mut tfe);
        if !no_pipe {
            t.c += median(&mut tc);
            t.c_compile += median(&mut tcc);
            t.c_exec += median(&mut tce);
        }
    }
    let ratio = |x: Duration| {
        if x.is_zero() {
            0.0
        } else {
            secs(t.a) / secs(x)
        }
    };
    if json {
        let passes: Vec<String> = t
            .pass_rwus
            .iter()
            .map(|(n, r, d)| {
                format!(
                    "{{\"pass\":\"{n}\",\"rwus_after\":{r},\"seconds\":{:.6}}}",
                    secs(*d)
                )
            })
            .collect();
        println!(
            "{{\"file\":\"{path}\",\"runs\":{runs},\"bricks\":{},\"skipped_scene_transforms\":{},\"pixel_ticks\":{},\"gates\":{},\"parse_s\":{:.6},\"a_s\":{:.6},\"b_s\":{:.6},\"c_s\":{:.6},\"c_compile_s\":{:.6},\"c_exec_s\":{:.6},\"lifted_rwus\":{},\"optimised_rwus\":{},\"actions\":{},\"a_evaluations\":{},\"b_dispatches\":{},\"c_dispatches\":{},\"c_pixel_writes\":{},\"max_plan_bytes\":{},\"max_scene_bytes\":{},\"max_live_state_bytes\":{},\"mismatches\":{},\"fused_s\":{:.6},\"fused_compile_s\":{:.6},\"fused_exec_s\":{:.6},\"fused_actions\":{},\"fused_dispatches\":{},\"carries\":{},\"fused_max_plan_bytes\":{},\"d_s\":{:.6},\"d_carried_bricks\":{},\"passes\":[{}]}}",
            t.bricks, t.skipped, t.pixel_ticks, t.gates, secs(t.parse), secs(t.a), secs(t.b), secs(t.c), secs(t.c_compile), secs(t.c_exec),
            t.lifted, t.optimised, t.actions, t.pixel_ticks, t.b_dispatch, t.c_dispatch, t.c_writes, t.plan_bytes, t.scene_bytes, t.peak_state, t.mismatches,
            secs(t.f), secs(t.f_compile), secs(t.f_exec), t.f_actions, t.f_dispatch, t.carries, t.f_plan_bytes, secs(t.d), t.d_carried, passes.join(",")
        );
    } else {
        println!("file {path}: {} field-only programme bricks ({} with scene transforms skipped), {runs} interleaved runs, medians summed", t.bricks, t.skipped);
        println!("  parse (shared by all paths)   {:9.4} s", secs(t.parse));
        println!("  A  VVF decoder                {:9.4} s", secs(t.a));
        if !no_ref {
            println!(
                "  B  WEFT-REF                   {:9.4} s   A/B {:.2}x",
                secs(t.b),
                ratio(t.b)
            );
        }
        println!("  C  WEFT-CPU, fused compile    {:9.4} s   A/C {:.2}x  (compile {:.4} s = {:.1}% of C, execute {:.4} s); {} actions",
            secs(t.f), ratio(t.f), secs(t.f_compile), 100.0 * secs(t.f_compile) / secs(t.f).max(1e-12), secs(t.f_exec), t.f_actions);
        println!("  D  VVF default, frame carry   {:9.4} s   A/D {:.2}x  C/D {:.2}x  ({} of {} bricks carried)",
            secs(t.d), ratio(t.d), secs(t.f) / secs(t.d).max(1e-12), t.d_carried, t.bricks);
        if !no_pipe {
            println!("  C' WEFT-CPU, pass pipeline    {:9.4} s   A/C' {:.2}x (compile {:.4} s = {:.1}% of C', execute {:.4} s)",
            secs(t.c), ratio(t.c), secs(t.c_compile), 100.0 * secs(t.c_compile) / secs(t.c).max(1e-12), secs(t.c_exec));
            println!(
                "  rwus: lifted {} (gates {}), optimised {}, actions {}",
                t.lifted, t.gates, t.optimised, t.actions
            );
            for (n, r, d) in &t.pass_rwus {
                println!("    pass {n:16} rwus after {r:10}  {:.4} s", secs(*d));
            }
            println!(
                "  C' pixel writes {} ({:.1}% of pixel-ticks), C' dispatches {}",
                t.c_writes,
                100.0 * t.c_writes as f64 / t.pixel_ticks.max(1) as f64,
                t.c_dispatch
            );
        }
        println!("  dispatch: A per-pixel gate evaluations {}, B active-RWU dispatches {}, C {} (incl. {} frame carries)",
            t.pixel_ticks, t.b_dispatch, t.f_dispatch, t.carries);
        println!("  memory: largest scene {} B, largest fused plan {} B, largest pipeline plan {} B, peak live ramp state {} B", t.scene_bytes, t.f_plan_bytes, t.plan_bytes, t.peak_state);
        println!(
            "  equality: {}",
            if t.mismatches == 0 {
                "every brick exact (A = B = C = D)".to_string()
            } else {
                format!("{} MISMATCHES", t.mismatches)
            }
        );
    }
    if t.mismatches > 0 {
        return Err("output mismatch".into());
    }
    Ok(())
}

fn samples(args: &mut Args) -> Result<(), String> {
    let limit = args.number("--bricks")?;
    let path = args.rest.first().ok_or("samples needs a file")?.clone();
    let mut f = open(&path)?;
    let plan = f.plan();
    let (mut n, mut frames) = (0usize, 0u64);
    let mut total = Duration::ZERO;
    for brick in 0..plan.brick_count() {
        if limit.is_some_and(|l| n >= l) {
            break;
        }
        let bytes = f
            .brick_bytes(brick, &vvf_limits())
            .map_err(|e| e.to_string())?;
        if kind(&bytes) != Kind::Samples {
            continue;
        }
        let (_, window) = plan.brick(brick);
        let (lo, hi) = plan.window(window);
        let s = Instant::now();
        let mut sink = |_t: u32, _f: &[Rgb]| -> Result<(), vvf_core::Error> {
            frames += 1;
            Ok(())
        };
        if let Some(r) = f.stream_brick(brick, 0, hi - lo, &vvf_limits(), &mut sink) {
            r.map_err(|e| e.to_string())?;
        }
        total += s.elapsed();
        n += 1;
    }
    println!(
        "file {path}: {n} samples bricks, {frames} tile frames, serial decode {:.3} s",
        secs(total)
    );
    Ok(())
}

fn verify(args: &mut Args) -> Result<(), String> {
    let programme_only = args.flag("--programme-only");
    let path = args.rest.first().ok_or("verify needs a file")?.clone();
    let mut f = open(&path)?;
    let plan = f.plan();
    let (mut ha, mut hc, mut hd) = (Sha256::new(), Sha256::new(), Sha256::new());
    let (mut prog, mut samp, mut fallback, mut carried) = (0usize, 0usize, 0usize, 0usize);
    for brick in 0..plan.brick_count() {
        let bytes = f
            .brick_bytes(brick, &vvf_limits())
            .map_err(|e| e.to_string())?;
        if kind(&bytes) == Kind::Samples {
            if programme_only {
                continue;
            }
            let (_, window) = plan.brick(brick);
            let (lo, hi) = plan.window(window);
            let mut sink = |_t: u32, frame: &[Rgb]| -> Result<(), vvf_core::Error> {
                for px in frame {
                    ha.update(px);
                    hc.update(px);
                    hd.update(px);
                }
                Ok(())
            };
            if let Some(r) = f.stream_brick(brick, 0, hi - lo, &vvf_limits(), &mut sink) {
                r.map_err(|e| e.to_string())?;
            }
            samp += 1;
            continue;
        }
        let scene = f
            .load_brick(brick, &vvf_limits())
            .map_err(|e| e.to_string())?;
        let frames = scene.field.frame_count;
        let c = if scene.is_field_only() {
            path_fused(scene.clone(), frames)?.0
        } else {
            fallback += 1;
            path_a(scene.clone(), frames)?
        };
        let (d, carry) = path_d(scene.clone(), frames)?;
        carried += usize::from(carry);
        let a = path_a(scene, frames)?;
        for px in a.iter().flatten() {
            ha.update(px);
        }
        for px in c.iter().flatten() {
            hc.update(px);
        }
        for px in d.iter().flatten() {
            hd.update(px);
        }
        prog += 1;
    }
    let (da, dc, dd) = (ha.finalize(), hc.finalize(), hd.finalize());
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    println!("file {path}: {prog} programme bricks ({fallback} fell back to A in path C, {carried} carried in path D), {samp} samples bricks hashed");
    println!("  path A sha256 {}", hex(&da));
    println!("  path C sha256 {}", hex(&dc));
    println!("  path D sha256 {}", hex(&dd));
    if da != dc || da != dd {
        return Err("stream hashes differ".into());
    }
    println!("  identical");
    Ok(())
}

fn lift_cmd(args: &mut Args) -> Result<(), String> {
    let brick: usize = args.number("--brick")?.ok_or("lift needs --brick K")?;
    let optimise = args.flag("--optimise");
    let set = args.passes()?;
    let path = args.rest.first().ok_or("lift needs a file")?.clone();
    let mut f = open(&path)?;
    let scene = f
        .load_brick(brick, &vvf_limits())
        .map_err(|e| e.to_string())?;
    let mut valid =
        lift::lift_scene(&scene, &vvf_limits(), &Limits::default()).map_err(|e| e.to_string())?;
    if optimise {
        valid = vvf_weft::passes::run(valid, set, &Limits::default())
            .map_err(|e| e.to_string())?
            .0;
    }
    print!("{}", text::print(valid.programme()));
    Ok(())
}

fn validate_cmd(files: &[String]) -> Result<(), String> {
    let path = files.first().ok_or("validate needs a file")?;
    let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let valid = text::parse(&src, &Limits::default()).map_err(|e| e.to_string())?;
    let d = valid.domain();
    let s = valid.shape();
    let output = d.pixels() as u64 * u64::from(d.frames) * 3;
    println!(
        "valid: domain {}x{}x{}, {} rwus, {} incidences, {} payload bytes, {} knots",
        d.width, d.height, d.frames, s.rwus, s.incidences, s.payload_bytes, s.knots
    );
    println!("contract (hard): output {} B for the full span, carry frame {} B; ramp state ≤ 24 B per live ramp pixel", output, d.pixels() * 3);
    Ok(())
}
