// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "vvf-audio-process-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn no_staging(&self) {
        for entry in fs::read_dir(&self.0).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.contains(".tmp") && !name.contains(".stage"), "{name}");
        }
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(command: &str, input: &Path, output: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vvf-audio"))
        .arg(command)
        .arg(input)
        .arg("-o")
        .arg(output)
        .args(flags)
        .output()
        .unwrap()
}
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn installed_interface_exact_parallel_seek_and_failure_publication() {
    let work = Workspace::new();
    let source = work.file("source.pcm");
    let samples: Vec<u8> = (0..5000i32)
        .flat_map(|n| [n * 3 - 7000, n * 3 - 7001])
        .flat_map(i32::to_le_bytes)
        .collect();
    fs::write(&source, &samples).unwrap();
    let serial = work.file("serial.vvfa");
    let parallel = work.file("parallel.vvfa");
    let flags = [
        "--rate",
        "48000",
        "--channels",
        "2",
        "--profile",
        "archival",
    ];
    success(run("encode", &source, &serial, &flags));
    let mut workers = flags.to_vec();
    workers.extend(["--workers", "4", "--queue-blocks", "4"]);
    success(run("encode", &source, &parallel, &workers));
    assert_eq!(fs::read(&serial).unwrap(), fs::read(&parallel).unwrap());
    let decoded = work.file("decoded.pcm");
    success(run(
        "decode",
        &serial,
        &decoded,
        &["--decode-ahead-blocks", "2"],
    ));
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    let excerpt = work.file("excerpt.pcm");
    success(run(
        "decode",
        &serial,
        &excerpt,
        &["--start", "4090", "--frames", "20"],
    ));
    assert_eq!(fs::read(&excerpt).unwrap(), samples[4090 * 8..4110 * 8]);
    assert!(!run("decode", &serial, &decoded, &[]).status.success());
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    assert!(!run("encode", &source, &source, &flags).status.success());
    assert_eq!(fs::read(&source).unwrap(), samples);

    let mut damaged = fs::read(&serial).unwrap();
    *damaged.last_mut().unwrap() ^= 0x80;
    let corrupt = work.file("corrupt.vvfa");
    fs::write(&corrupt, damaged).unwrap();
    for (name, flags) in [
        ("failed-sync.pcm", Vec::new()),
        ("failed-lane.pcm", vec!["--decode-ahead-blocks", "2"]),
    ] {
        let output = work.file(name);
        let result = run("decode", &corrupt, &output, &flags);
        assert!(!result.status.success());
        assert!(!output.exists());
        assert!(!result.stderr.is_empty());
    }
    work.no_staging();
}

#[test]
fn standalone_float_words_and_invalid_invocations() {
    let work = Workspace::new();
    let source = work.file("float.pcm");
    let words = [0u32, 0x8000_0000, 0x7fc0_1234, 0xff80_0000, 1, u32::MAX];
    let expected: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    fs::write(&source, &expected).unwrap();
    let encoded = work.file("float.vvfa");
    success(run(
        "encode",
        &source,
        &encoded,
        &[
            "--rate",
            "96000",
            "--channels",
            "1",
            "--format",
            "f32-bits",
            "--profile",
            "archival",
            "--workers",
            "2",
        ],
    ));
    let decoded = work.file("float-decoded.pcm");
    success(run("decode", &encoded, &decoded, &[]));
    assert_eq!(fs::read(&decoded).unwrap(), expected);
    let bad = work.file("invalid.vvfa");
    assert!(!run("encode", &source, &bad, &["--profile", "unknown"])
        .status
        .success());
    assert!(!bad.exists());
    for flag in ["--help", "--version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_vvf-audio"))
            .arg(flag)
            .output()
            .unwrap();
        if flag == "--help" {
            assert!(String::from_utf8_lossy(&output.stdout).contains("default|balanced|archival"));
        }
        success(output);
    }
    assert!(!Command::new(env!("CARGO_BIN_EXE_vvf-audio"))
        .arg("unsupported")
        .output()
        .unwrap()
        .status
        .success());
    work.no_staging();
}
