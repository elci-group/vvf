//! Source-relative span pipelining: medium, timing and worker count never
//! change the canonical file; failed lookahead leaves no output or spill.
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use vvf_core::{Limits, Video};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let path = std::env::temp_dir().join(format!("vvf-async-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn run(args: &[&str], input: Option<&[u8]>) -> Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        child.stdin.take().unwrap().write_all(input)?;
    }
    Ok(child.wait_with_output()?)
}
fn okay(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn number(report: &str, key: &str) -> usize {
    report
        .split_whitespace()
        .find_map(|word| word.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("missing {key}: {report}"))
        .parse()
        .unwrap()
}

#[test]
fn media_workers_overlap_and_budget_preserve_canonical_bytes() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.path("source.rgbv");
    let raw = vvf_verify::source_encode(&vvf_verify::synthetic("noise")?, &Limits::default())?;
    std::fs::write(&source, &raw)?;
    for budgeted in [false, true] {
        let mut baseline = None;
        for workers in ["1", "2", "4", "8"] {
            for ram in ["0", "1048576"] {
                for serial in [false, true] {
                    let target = dir.path(&format!("out-{budgeted}-{workers}-{ram}-{serial}.vvf"));
                    let mut args = vec![
                        "encode",
                        &source,
                        "-o",
                        &target,
                        "--tiled",
                        "--tile-edge",
                        "64",
                        "--window-frames",
                        "3",
                        "--span-frames",
                        "7",
                        "--workers",
                        workers,
                        "--spill-memory",
                        ram,
                        "--no-regional-gain",
                    ];
                    if budgeted {
                        args.extend(["--memory-budget", "48MiB"]);
                    }
                    if serial {
                        args.push("--no-span-overlap");
                    }
                    let report = okay(&run(&args, None)?);
                    if serial || workers == "1" {
                        assert_eq!(number(&report, "overlapped_pairs"), 0);
                    } else {
                        assert_eq!(number(&report, "overlapped_pairs"), 4);
                    }
                    assert_eq!(number(&report, "ram_spans"), if ram == "0" { 0 } else { 5 });
                    assert_eq!(
                        number(&report, "disk_spans"),
                        if ram == "0" { 5 } else { 0 }
                    );
                    assert!(number(&report, "peak_spill_ram_bytes") <= 2 * 1048576);
                    if budgeted {
                        assert!(number(&report, "ledger_peak_bytes") <= 48 * 1048576);
                    }
                    let bytes = std::fs::read(&target)?;
                    if let Some(reference) = &baseline {
                        assert_eq!(&bytes, reference);
                    } else {
                        baseline = Some(bytes);
                    }
                    let decoded = dir.path("decoded.rgbv");
                    okay(&run(&["decode", &target, "-o", &decoded], None)?);
                    assert_eq!(std::fs::read(&decoded)?, raw);
                    std::fs::remove_file(decoded)?;
                    std::fs::remove_file(target)?;
                }
            }
        }
    }
    assert_eq!(std::fs::read_dir(&dir.0)?.count(), 1);
    Ok(())
}

#[test]
fn ram_needs_no_spill_directory_and_lookahead_failure_reclaims_files() -> Result<()> {
    let dir = Scratch::new()?;
    let raw = vvf_verify::source_encode(&vvf_verify::synthetic("moving")?, &Limits::default())?;
    let target = dir.path("out.vvf");
    let absent = dir.path("absent");
    let args = [
        "encode",
        "-",
        "-o",
        &target,
        "--tiled",
        "--window-frames",
        "3",
        "--span-frames",
        "7",
        "--workers",
        "4",
        "--spill-memory",
        "1048576",
        "--spill-dir",
        &absent,
        "--no-regional-gain",
    ];
    let report = okay(&run(&args, Some(&raw))?);
    assert_eq!(number(&report, "ram_spans"), 5);
    assert!(!Path::new(&absent).exists());
    std::fs::remove_file(&target)?;
    let quota_args = [
        "encode",
        "-",
        "-o",
        &target,
        "--tiled",
        "--window-frames",
        "3",
        "--span-frames",
        "7",
        "--workers",
        "4",
        "--spill-memory",
        "0",
        "--spill-quota",
        "1000000",
        "--no-regional-gain",
    ];
    let quota_report = okay(&run(&quota_args, Some(&raw))?);
    assert_eq!(number(&quota_report, "disk_spans"), 5);
    assert_eq!(number(&quota_report, "overlapped_pairs"), 0);
    std::fs::remove_file(&target)?;
    // First span is valid; lookahead fails while the first consolidates.
    let truncated = &raw[..24 + 12 * 16 * 12 * 3 + 1];
    let args = [
        "encode",
        "-",
        "-o",
        &target,
        "--tiled",
        "--window-frames",
        "3",
        "--span-frames",
        "7",
        "--workers",
        "4",
        "--spill-memory",
        "0",
        "--spill-dir",
        dir.0.to_str().unwrap(),
        "--no-regional-gain",
    ];
    let failed = run(&args, Some(truncated))?;
    assert!(!failed.status.success());
    assert!(!Path::new(&target).exists());
    assert_eq!(std::fs::read_dir(&dir.0)?.count(), 0);
    Ok(())
}

#[test]
fn overflowing_ram_store_falls_back_without_changing_output() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.path("noise.rgbv");
    let mut seed = 7u32;
    let mut sample = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    let video = Video {
        width: 128,
        height: 96,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..40)
            .map(|_| {
                (0..128 * 96)
                    .map(|_| [sample(), sample(), sample()])
                    .collect()
            })
            .collect(),
    };
    let raw = vvf_verify::source_encode(&video, &Limits::default())?;
    std::fs::write(&source, &raw)?;
    let mut baseline = None;
    for ram in ["0", "1048576", "4194304"] {
        let target = dir.path(&format!("out-{ram}.vvf"));
        let report = okay(&run(
            &[
                "encode",
                &source,
                "-o",
                &target,
                "--tiled",
                "--window-frames",
                "4",
                "--span-frames",
                "40",
                "--workers",
                "2",
                "--spill-memory",
                ram,
                "--no-motion",
                "--no-gain-curves",
                "--no-curve-fitting",
                "--no-regional-gain",
                "--max-work",
                "100000000000",
            ],
            None,
        )?);
        assert_eq!(number(&report, "disk_spans"), usize::from(ram != "4194304"));
        let bytes = std::fs::read(&target)?;
        if let Some(reference) = &baseline {
            assert_eq!(&bytes, reference);
        } else {
            baseline = Some(bytes);
        }
        okay(&run(
            &[
                "verify",
                &target,
                "--source",
                &source,
                "--window-frames",
                "2",
                "--max-work",
                "100000000000",
            ],
            None,
        )?);
        std::fs::remove_file(target)?;
    }
    assert_eq!(std::fs::read_dir(&dir.0)?.count(), 1);
    Ok(())
}

#[test]
fn lookahead_yields_to_full_brick_parallelism_and_intra_brick_helpers() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.path("source.rgbv");
    let target = dir.path("out.vvf");
    let raw = vvf_verify::source_encode(&vvf_verify::synthetic("noise")?, &Limits::default())?;
    std::fs::write(&source, raw)?;
    let report = okay(&run(
        &[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--tile-edge",
            "6",
            "--window-frames",
            "3",
            "--span-frames",
            "7",
            "--workers",
            "2",
            "--no-regional-gain",
        ],
        None,
    )?);
    assert_eq!(number(&report, "overlapped_pairs"), 0);
    std::fs::remove_file(&target)?;
    // An unbounded numerical cap is not a finite reservation estimate. The
    // ledger is always bounded (1 GiB by default), so the cap is narrowed to
    // its headroom and the lookahead arithmetic cannot overflow.
    let cap = usize::MAX.to_string();
    let report = okay(&run(
        &[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--tile-edge",
            "64",
            "--window-frames",
            "3",
            "--span-frames",
            "7",
            "--workers",
            "2",
            "--spill-memory",
            "0",
            "--max-output-bytes",
            &cap,
            "--no-regional-gain",
        ],
        None,
    )?);
    assert!(report.contains("memory_budget=1073741824"), "{report}");
    std::fs::remove_file(&target)?;
    let video = Video {
        width: 128,
        height: 128,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[30, 40, 50]; 128 * 128]; 140],
    };
    std::fs::write(
        &source,
        vvf_verify::source_encode(&video, &Limits::default())?,
    )?;
    let report = okay(&run(
        &[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--tile-edge",
            "128",
            "--window-frames",
            "8",
            "--span-frames",
            "70",
            "--workers",
            "2",
            "--memory-budget",
            "64MiB",
            "--no-regional-gain",
        ],
        None,
    )?);
    assert_eq!(number(&report, "overlapped_pairs"), 0);
    assert!(number(&report, "helper_threads") > 0);
    Ok(())
}
