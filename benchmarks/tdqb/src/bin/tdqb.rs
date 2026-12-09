// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Run the bounded TDQB-1 smoke corpus and write the manifest and results.
//! The full §6 matrix is not generated.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use vvf_tdqb::faults::{self, InjectedFault};
use vvf_tdqb::generate::{self, clip};
use vvf_tdqb::primitives::{self, DigestOnly};
use vvf_tdqb::profiles::{self, AssuranceProfile, ProfileRun};
use vvf_tdqb::qualify::{self, Manifest};
use vvf_tdqb::{census, digest, planner, snapshot};

const REPEATS: usize = 3;

fn main() {
    if env::args().any(|arg| arg == "--ees-warm") {
        if let Err(error) = ees_warm_only() {
            eprintln!("tdqb: {error}");
            std::process::exit(1);
        }
        return;
    }
    if env::args().any(|arg| arg == "--ees") {
        if let Err(error) = ees_only() {
            eprintln!("tdqb: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = run() {
        eprintln!("tdqb: {error}");
        std::process::exit(1);
    }
}

/// Later playback on a retained decoder. Writes a new results file and does
/// not rewrite the cold EES-01 manifest or the locked smoke artifacts.
fn ees_warm_only() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reuse =
        vvf_tdqb::ees::probe_warm(vvf_tdqb::ees::EES_REPEATS).map_err(|error| error.to_string())?;
    for clip in &reuse.clips {
        for candidate in &clip.candidates {
            if candidate.available
                && (candidate.incorrect_first != 0 || candidate.incorrect_retained != 0)
            {
                return Err(format!(
                    "{} {} retained playback inexact (first {}, warm {})",
                    clip.name,
                    candidate.id,
                    candidate.incorrect_first,
                    candidate.incorrect_retained
                ));
            }
        }
    }
    let json = vvf_tdqb::ees::render_warm(
        &reuse,
        &revision(),
        &format!("{}-{}", env::consts::ARCH, env::consts::OS),
        peak_rss_kib().unwrap_or(0),
    );
    let path = root.join("results/ees-01-warm-reuse.json");
    fs::write(&path, json).map_err(|error| error.to_string())?;
    println!(
        "wrote {} (peak rss {} KiB)",
        path.display(),
        peak_rss_kib().unwrap_or(0)
    );
    Ok(())
}

/// EES-01 only. Leaves the locked smoke artifacts and the primitives file
/// where they are.
fn ees_only() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let attribution =
        vvf_tdqb::ees::probe(vvf_tdqb::ees::EES_REPEATS).map_err(|error| error.to_string())?;
    for clip in &attribution.clips {
        for candidate in &clip.candidates {
            if candidate.available && candidate.incorrect != 0 {
                return Err(format!(
                    "{} {} playback inexact ({})",
                    clip.name, candidate.id, candidate.incorrect
                ));
            }
        }
    }
    let json = vvf_tdqb::ees::render(
        &attribution,
        &revision(),
        &format!("{}-{}", env::consts::ARCH, env::consts::OS),
        peak_rss_kib().unwrap_or(0),
    );
    let path = root.join("results/ees-01-decoder-costs.json");
    fs::write(&path, json).map_err(|error| error.to_string())?;
    println!(
        "wrote {} (peak rss {} KiB)",
        path.display(),
        peak_rss_kib().unwrap_or(0)
    );
    Ok(())
}

fn run() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut censuses = Vec::new();
    let mut runs = Vec::new();
    let mut digest_rows = Vec::new();
    for spec in generate::executed_subset() {
        let video = clip(spec.pattern, spec.width, spec.height, spec.frames);
        let measured = census::measure(&video).map_err(|error| error.to_string())?;
        if measured.incorrect_samples != 0
            || measured.max_abs_error != 0
            || measured.rejections != 0
        {
            return Err(format!("{} census found reconstruction error", spec.name));
        }
        censuses.push((spec.name, measured));
        for repeat in 0..REPEATS {
            let compiled = profiles::compile(&video).map_err(|error| error.to_string())?;
            let digest_only_ns = if repeat == 0 {
                Some(
                    profiles::digest_only_ns(&video, &compiled.bytes)
                        .map_err(|error| error.to_string())?,
                )
            } else {
                None
            };
            for profile in AssuranceProfile::all() {
                let run = profiles::measure_compiled(*profile, &video, &compiled)
                    .map_err(|error| error.to_string())?;
                if run.audit_incorrect_samples != 0 || !run.digests_match {
                    return Err(format!("{} {} audit failed", spec.name, profile.name()));
                }
                if repeat == 0 && *profile == AssuranceProfile::T1 {
                    digest_rows.push(DigestOnly {
                        clip: spec.name,
                        digest_only_ns: digest_only_ns.unwrap_or(0),
                        t1_base_ns: run.compile_ns.saturating_add(run.decode_ns),
                    });
                }
                runs.push((spec.name, run));
            }
        }
    }
    let faults = faults::inject_all().map_err(|error| error.to_string())?;
    let scars = ["T0", "T1", "T2", "T3", "T4", "T2-sidecar", "T4-sidecar"]
        .into_iter()
        .map(|profile| faults::scar(&faults, profile))
        .collect::<Vec<_>>();
    let t4_clean = scars
        .iter()
        .find(|scar| scar.profile == "T4")
        .is_some_and(|scar| scar.affecting > 0 && scar.accepted_incorrect == 0);
    let revision = revision();
    let trials = generate::executed_subset().len() as u64;
    let corpus_digest = corpus_digest(&censuses);
    let manifest = Manifest::pending(
        &revision,
        &format!("{}-{}", env::consts::ARCH, env::consts::OS),
        &corpus_digest,
        trials,
        0,
        t4_clean,
    );
    let results = render(&revision, &censuses, &runs, &faults, &scars, &manifest);
    let results_path = root.join("results/tdqb-1-bounded.json");
    let manifest_path = root.join("qualification/dqm.toml");
    // The first smoke run is the report's locked artifact. A later harness
    // run must not replace it. Delete the file to record a new census.
    if results_path.is_file() {
        println!("left {}", results_path.display());
    } else {
        fs::write(&results_path, results).map_err(|error| error.to_string())?;
        fs::write(&manifest_path, manifest.toml()).map_err(|error| error.to_string())?;
        println!(
            "wrote {} and {}",
            results_path.display(),
            manifest_path.display()
        );
    }
    let synthetics = primitives::probe_synthetics();
    let piecewise = primitives::probe_piecewise_gradient();
    for probe in synthetics.iter().chain(std::iter::once(&piecewise)) {
        if probe.compiled && !probe.exact {
            return Err(format!(
                "{} reconstructed with {} incorrect samples",
                probe.name, probe.incorrect_samples
            ));
        }
    }
    let motion = primitives::motion_contract().map_err(|error| error.to_string())?;
    let gain = primitives::gain_contract().map_err(|error| error.to_string())?;
    let stack = primitives::motion_stack_contract().map_err(|error| error.to_string())?;
    let gain_span = primitives::gain_span_contract().map_err(|error| error.to_string())?;
    let modulation = primitives::modulation_contract().map_err(|error| error.to_string())?;
    let gain_motion = primitives::gain_motion_contract().map_err(|error| error.to_string())?;
    let regional = primitives::regional_contract().map_err(|error| error.to_string())?;
    let temporal = primitives::temporal_root_contract().map_err(|error| error.to_string())?;
    let zonal = primitives::zonal_contract().map_err(|error| error.to_string())?;
    let break_rule = primitives::break_rule_contract().map_err(|error| error.to_string())?;
    let population = primitives::population_contract().map_err(|error| error.to_string())?;
    let plan_reuse = primitives::plan_reuse_contract().map_err(|error| error.to_string())?;
    let planner_rows = planner::probe_planner();
    for row in &planner_rows {
        if !row.exact {
            return Err(format!(
                "{} planner scene inexact: {} samples, {}",
                row.name, row.incorrect_samples, row.error
            ));
        }
    }
    let piecewise_triangle = planner::probe_piecewise_triangle();
    if !piecewise_triangle.exact {
        return Err(format!(
            "piecewise triangle inexact: {} samples, {}",
            piecewise_triangle.incorrect_samples, piecewise_triangle.error
        ));
    }
    let mut brick_contest = planner::probe_contests();
    brick_contest.extend(planner::probe_long_contests());
    for row in &brick_contest {
        if !row.exact {
            return Err(format!("{} brick contest inexact: {}", row.name, row.error));
        }
    }
    let playback = planner::probe_playback(planner::PLAYBACK_REPEATS);
    for row in &playback {
        if !row.exact {
            return Err(format!("{} playback inexact: {}", row.name, row.error));
        }
    }
    let snapshot = snapshot::measure()?;
    if !snapshot.exact {
        return Err(format!(
            "snapshot contract inexact: {} incorrect, max {}, {}",
            snapshot.incorrect_samples, snapshot.max_abs_error, snapshot.failure
        ));
    }
    for contract in [
        &motion,
        &gain,
        &stack,
        &gain_span,
        &modulation,
        &gain_motion,
        &regional,
        &temporal,
        &zonal,
        &break_rule,
        &population,
        &plan_reuse,
    ] {
        if !contract.exact {
            return Err(format!(
                "{} contract inexact: {} samples, max {}",
                contract.name, contract.incorrect_samples, contract.max_abs_error
            ));
        }
    }
    let primitive_json = primitives::render(
        &revision,
        &format!("{}-{}", env::consts::ARCH, env::consts::OS),
        &synthetics,
        &piecewise,
        &motion,
        &gain,
        &stack,
        &gain_span,
        &modulation,
        &gain_motion,
        &regional,
        &temporal,
        &zonal,
        &break_rule,
        &population,
        &plan_reuse,
        &snapshot,
        &planner_rows,
        &piecewise_triangle,
        &brick_contest,
        &playback,
        &digest_rows,
    );
    let primitive_path = root.join("results/tdqb-1-primitives.json");
    fs::write(&primitive_path, primitive_json).map_err(|error| error.to_string())?;
    let unqualified = synthetics.iter().filter(|probe| !probe.compiled).count();
    println!(
        "wrote {} (unqualified synthetics {}, peak rss {} KiB)",
        primitive_path.display(),
        unqualified,
        peak_rss_kib().unwrap_or(0)
    );
    Ok(())
}

fn corpus_digest(censuses: &[(&str, census::Census)]) -> String {
    let mut hash = vvf_verify::Sha256::default();
    for (name, census) in censuses {
        hash.update(name.as_bytes());
        hash.update(census.source_digest.as_bytes());
    }
    digest::hex(&hash.finish())
}

fn render(
    revision: &str,
    censuses: &[(&str, census::Census)],
    runs: &[(&str, ProfileRun)],
    faults: &[InjectedFault],
    scars: &[faults::Scar],
    manifest: &Manifest,
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    push(&mut out, "schema", "vvf.tdqb-1.bounded/v1", true);
    push(&mut out, "revision", revision, true);
    push(
        &mut out,
        "architecture",
        &format!("{}-{}", env::consts::ARCH, env::consts::OS),
        true,
    );
    out.push_str(&format!("  \"repeats\": {REPEATS},\n"));
    out.push_str(&format!(
        "  \"fixed_resolution_channel_samples\": {},\n",
        generate::fixed_resolution_channel_samples()
    ));
    out.push_str(&format!(
        "  \"executed_channel_samples\": {},\n",
        generate::executed_channel_samples()
    ));
    out.push_str(&format!(
        "  \"peak_rss_kib\": {},\n",
        peak_rss_kib().unwrap_or(0)
    ));
    out.push_str(&format!(
        "  \"rule_of_three_at_clip_level\": {:.8},\n",
        qualify::rule_of_three(generate::executed_subset().len() as u64)
    ));
    out.push_str("  \"census\": [\n");
    for (index, (name, census)) in censuses.iter().enumerate() {
        let comma = if index + 1 == censuses.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str(&format!(
            "    {{\"clip\":{name:?},\"channel_samples\":{samples},\"incorrect_samples\":{bad},\"incorrect_frames\":{frames},\"gates\":{gates},\"incorrect_gates\":0,\"constant_gates\":{constant},\"linear_gates\":{linear},\"piecewise_gates\":{piecewise},\"raw_gates\":{raw},\"motion_caches\":{motion},\"modulation\":{modulation},\"gain\":{gain},\"regional_gain\":{regional},\"field_only\":{field_only},\"wire_version\":{wire},\"payload_bytes\":{bytes},\"corrections\":{corrections},\"rejections\":{rejections},\"retries\":{retries},\"max_abs_error\":{error},\"compile_ns\":{compile},\"resident_verify_ns\":{verify},\"reconstruct_ns\":{reconstruct},\"compare_ns\":{compare}}}{comma}",
            name = name,
            samples = census.channel_samples,
            bad = census.incorrect_samples,
            frames = census.incorrect_frames,
            gates = census.gates,
            constant = census.constant_gates,
            linear = census.linear_gates,
            piecewise = census.piecewise_gates,
            raw = census.raw_gates,
            motion = census.motion_caches,
            modulation = census.modulation,
            gain = census.gain,
            regional = census.regional_gain,
            field_only = census.field_only,
            wire = census.wire_version,
            bytes = census.payload_bytes,
            corrections = census.corrections,
            rejections = census.rejections,
            retries = census.retries,
            error = census.max_abs_error,
            compile = census.compile_ns,
            verify = census.resident_verify_ns,
            reconstruct = census.reconstruct_ns,
            compare = census.compare_ns,
        ));
    }
    out.push_str("  ],\n");
    out.push_str("  \"profiles\": [\n");
    for (index, (name, run)) in runs.iter().enumerate() {
        let comma = if index + 1 == runs.len() { "\n" } else { ",\n" };
        out.push_str(&format!(
            "    {{\"clip\":{name:?},\"profile\":{profile:?},\"compile_ns\":{compile},\"decode_ns\":{decode},\"extra_ns\":{extra},\"audit_ns\":{audit},\"audit_max_error\":{error},\"audit_incorrect_samples\":{bad},\"payload_bytes\":{bytes},\"digests_match\":{matched}}}{comma}",
            name = name,
            profile = run.profile,
            compile = run.compile_ns,
            decode = run.decode_ns,
            extra = run.extra_ns,
            audit = run.audit_ns,
            error = run.audit_max_error,
            bad = run.audit_incorrect_samples,
            bytes = run.payload_bytes,
            matched = run.digests_match,
        ));
    }
    out.push_str("  ],\n");
    out.push_str("  \"faults\": [\n");
    for (index, fault) in faults.iter().enumerate() {
        let comma = if index + 1 == faults.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str(&format!(
            "    {{\"name\":{name:?},\"row\":{row:?},\"executed\":{executed},\"affects\":{affects},\"note\":{note:?},\"normative_error\":{error:?},\"t0\":{t0},\"t1\":{t1},\"t2\":{t2},\"t3\":{t3},\"t4\":{t4},\"t2_sidecar\":{t2s},\"t4_sidecar\":{t4s}}}{comma}",
            name = fault.name,
            row = fault.directive_row,
            executed = fault.executed,
            affects = fault.affects_reconstruction,
            note = fault.note,
            error = fault.normative_error,
            t0 = fault.t0_accepts_incorrect,
            t1 = fault.t1_accepts_incorrect,
            t2 = fault.t2_accepts_incorrect,
            t3 = fault.t3_accepts_incorrect,
            t4 = fault.t4_accepts_incorrect,
            t2s = fault.t2_accepts_replaced_sidecar,
            t4s = fault.t4_accepts_replaced_sidecar,
        ));
    }
    out.push_str("  ],\n");
    out.push_str("  \"scar\": [\n");
    for (index, scar) in scars.iter().enumerate() {
        let comma = if index + 1 == scars.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str(&format!(
            "    {{\"profile\":{profile:?},\"accepted_incorrect\":{accepted},\"affecting\":{affecting}}}{comma}",
            profile = scar.profile,
            accepted = scar.accepted_incorrect,
            affecting = scar.affecting,
        ));
    }
    out.push_str("  ],\n");
    out.push_str(&format!(
        "  \"qualification_status\": {:?}\n",
        manifest.qualification_status
    ));
    out.push_str("}\n");
    out
}

fn push(out: &mut String, key: &str, value: &str, comma: bool) {
    out.push_str(&format!("  \"{key}\": {value:?}"));
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn revision() -> String {
    let short = command(&["rev-parse", "--short", "HEAD"]);
    let dirty = command(&["status", "--porcelain"]);
    match (short, dirty) {
        (Some(rev), Some(status)) if !status.is_empty() => format!("{rev}-dirty"),
        (Some(rev), _) => rev,
        _ => "unknown".into(),
    }
}

fn command(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn peak_rss_kib() -> Option<u64> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}
