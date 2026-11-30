//! VVF-TD-003 Phase 0 probe: per-stage heap attribution with a counting allocator.
//! The counting allocator needs `unsafe impl GlobalAlloc`; this crate is a
//! measurement tool outside the workspace and its `forbid(unsafe_code)` lint.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
struct Count;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() { let c = CUR.fetch_add(l.size(), Relaxed) + l.size(); PEAK.fetch_max(c, Relaxed); ALLOCS.fetch_add(1, Relaxed); }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { System.dealloc(p, l); CUR.fetch_sub(l.size(), Relaxed); }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            if n > l.size() { let c = CUR.fetch_add(n - l.size(), Relaxed) + n - l.size(); PEAK.fetch_max(c, Relaxed); } else { CUR.fetch_sub(l.size() - n, Relaxed); }
            ALLOCS.fetch_add(1, Relaxed);
        }
        q
    }
}
#[global_allocator]
static A: Count = Count;

use vvf_compiler::experts::*;
use vvf_compiler::{compile, compile_scene, SceneCompileOptions};
use vvf_container::EncodeOptions;
use vvf_core::{GateKind, Limits, Programme, Video, Gate, Rgb};

struct Stage { name: String, live_in: usize, peak: usize, live_out: usize, secs: f64, allocs: u64 }
struct Rec { stages: Vec<Stage>, extra: Vec<(String, String)> }
impl Rec {
    fn run<T>(&mut self, name: &str, f: impl FnOnce() -> T) -> T {
        let live_in = CUR.load(Relaxed); PEAK.store(live_in, Relaxed); let a0 = ALLOCS.load(Relaxed);
        let t = Instant::now(); let r = f(); let secs = t.elapsed().as_secs_f64();
        self.stages.push(Stage { name: name.into(), live_in, peak: PEAK.load(Relaxed), live_out: CUR.load(Relaxed), secs, allocs: ALLOCS.load(Relaxed) - a0 });
        r
    }
    fn kv(&mut self, k: &str, v: impl ToString) { self.extra.push((k.into(), v.to_string())); }
}
fn programme_stats(rec: &mut Rec, p: &Programme, tag: &str) {
    let (mut kinds, mut gates) = ([0usize; 4], 0usize);
    let (mut cap_bytes, mut exact_bytes) = (p.pixels.capacity() * 24, p.pixels.len() * 24);
    for px in &p.pixels {
        gates += px.len();
        cap_bytes += px.capacity() * std::mem::size_of::<Gate>();
        exact_bytes += px.len() * std::mem::size_of::<Gate>();
        for g in px {
            match &g.kind {
                GateKind::Constant => kinds[0] += 1,
                GateKind::Linear { .. } => kinds[1] += 1,
                GateKind::PiecewiseLinear { knots } => { kinds[2] += 1; cap_bytes += knots.capacity() * 8; exact_bytes += knots.len() * 8; }
                GateKind::Raw { samples } => { kinds[3] += 1; cap_bytes += samples.capacity() * std::mem::size_of::<Rgb>(); exact_bytes += samples.len() * 3; }
            }
        }
    }
    rec.kv(&format!("{tag}.gates"), gates);
    rec.kv(&format!("{tag}.kinds_const_lin_pw_raw"), format!("{:?}", kinds));
    rec.kv(&format!("{tag}.capacity_bytes"), cap_bytes);
    rec.kv(&format!("{tag}.exact_capacity_bytes"), exact_bytes);
    rec.kv(&format!("{tag}.capacity_B_per_px"), format!("{:.1}", cap_bytes as f64 / p.pixels.len() as f64));
    rec.kv(&format!("{tag}.exact_B_per_px"), format!("{:.1}", exact_bytes as f64 / p.pixels.len() as f64));
}
fn expert(id: &str) -> ExpertDescriptor { *EXPERT_REGISTRY.iter().find(|e| e.id == id).expect("expert id") }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, w, h, n, mode) = (&a[1], a[2].parse::<u32>().unwrap(), a[3].parse::<u32>().unwrap(), a[4].parse::<usize>().unwrap(), a[5].as_str());
    let mut rec = Rec { stages: vec![], extra: vec![] };
    let mut limits = Limits::default();
    limits.max_work = 100_000_000_000; limits.max_output_bytes = 1 << 30;
    let px = (w * h) as usize;
    let video = rec.run("ingest", || {
        let raw = std::fs::read(path).unwrap();
        Video { width: w, height: h, timebase_num: 1, timebase_den: 24,
            frames: (0..n).map(|f| raw[f * px * 3..(f + 1) * px * 3].chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()).collect() }
    });
    let mut opts = SceneCompileOptions::default();
    opts.pixels.max_work = 100_000_000_000;
    let enc = EncodeOptions { shared_functions: true, subspacing: true, dcss: true, null_classing: true };
    let prof: ExpertProfile = "storage".parse().unwrap();
    let outcome: Result<(), vvf_core::Error> = (|| {
        match mode {
            "pixels" => {
                let p = rec.run("compile_pixels", || compile(&video, &opts.pixels, &limits))?;
                programme_stats(&mut rec, &p, "programme");
            }
            m if m.starts_with("scene") => {
                // scene-min: all optional stages off; scene-no<x>: defaults minus x; scene: defaults.
                let mut o = opts.clone();
                if m == "scene-min" { o.motion_cache = false; o.curve_fitting = false; o.gain_curves = false; o.max_break_diff_depth = 0; }
                if m == "scene-nomotion" { o.motion_cache = false; }
                if m == "scene-nocurve" { o.curve_fitting = false; }
                if m == "scene-nogain" { o.gain_curves = false; }
                if m == "scene-nomod" { o.max_break_diff_depth = 0; o.curve_fitting = false; }
                let s = rec.run("compile_scene", || compile_scene(&video, &o, &limits))?;
                programme_stats(&mut rec, &s.field, "field");
                rec.kv("motion", s.motion.len()); rec.kv("modulation", s.modulation.is_some()); rec.kv("gain", s.gain.is_some());
            }
            m if m.starts_with("expert-") || m == "full" => {
                #[cfg(feature = "wt")]
                let (primary, alt) = { let r = rec.run("compile_scene_alternatives", || vvf_compiler::compile_scene_alternatives(&video, &opts, &limits))?; (r.primary, r.field_only) };
                #[cfg(not(feature = "wt"))]
                let (primary, alt): (vvf_core::Scene, Option<vvf_core::Scene>) = (rec.run("compile_scene", || compile_scene(&video, &opts, &limits))?, None);
                programme_stats(&mut rec, &primary.field, "field");
                rec.kv("field_only_retained", alt.is_some());
                let enabled: Vec<ExpertDescriptor> = if m == "full" { EXPERT_REGISTRY.to_vec() }
                    else if m == "expert-native-reference" { vec![NATIVE_REFERENCE] }
                    else { vec![NATIVE_REFERENCE, expert(&m[7..])] };
                #[cfg(feature = "wt")]
                let sel = rec.run("expert_selection", || match &alt { Some(f) => select_encoding_over_scenes(&[&primary, f], &enc, &prof, &limits, &enabled), None => select_encoding_with_experts(&primary, &enc, &prof, &limits, &enabled) })?;
                #[cfg(not(feature = "wt"))]
                let sel = rec.run("expert_selection", || select_encoding_with_experts(&primary, &enc, &prof, &limits, &enabled))?;
                rec.kv("selected", sel.expert.id); rec.kv("selected_bytes", sel.bytes.len()); rec.kv("reference_bytes", sel.reference_bytes);
                for c in &sel.candidates { rec.kv(&format!("cand.{}", c.expert.id), format!("{:?}/{:?}", c.bytes, c.reason)); }
                if m == "full" {
                    if let Ok(scene) = vvf_container::parse_scene(&sel.bytes, &limits) {
                        rec.run("final_verify_decode", || -> Result<(), vvf_core::Error> {
                            let d = vvf_decoder::Decoder::new_scene(scene, limits)?;
                            let v = d.decode_sequence(0, n as u32)?;
                            assert_eq!(v.frames, video.frames); Ok(())
                        })?;
                    } else { rec.kv("final_verify", "skipped: selected container is not a native scene"); }
                }
            }
            _ => panic!("mode"),
        }
        Ok(())
    })();
    let mib = |b: usize| b as f64 / 1048576.0;
    let stages: Vec<String> = rec.stages.iter().map(|s| format!(
        "{{\"stage\":\"{}\",\"live_in_mib\":{:.2},\"peak_mib\":{:.2},\"peak_over_in_mib\":{:.2},\"live_out_mib\":{:.2},\"secs\":{:.2},\"allocs\":{}}}",
        s.name, mib(s.live_in), mib(s.peak), mib(s.peak - s.live_in), mib(s.live_out), s.secs, s.allocs)).collect();
    let extra: Vec<String> = rec.extra.iter().map(|(k, v)| format!("\"{}\":{:?}", k, v)).collect();
    println!("{{\"w\":{w},\"h\":{h},\"frames\":{n},\"mode\":\"{mode}\",\"outcome\":{:?},\"stages\":[{}],{}}}",
        format!("{:?}", outcome.err()), stages.join(","), extra.join(","));
}
