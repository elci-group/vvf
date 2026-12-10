// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn run(command: &str, source: impl AsRef<[u8]>) -> Output {
    static NONCE: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "vvf-weft-{}-{}.weft",
        std::process::id(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .expect("create WEFT source");
    file.write_all(source.as_ref()).expect("write WEFT source");
    drop(file);
    let result = Command::new(env!("CARGO_BIN_EXE_weft"))
        .arg(command)
        .arg(&path)
        .output();
    let _ = fs::remove_file(path);
    result.expect("run weft")
}

#[test]
fn check_and_dump_use_validated_plan() {
    let canonical = "weft 1\ncanvas 4 2\nfill 0 0 4 2 #2030ab\nemit 0\n";
    let source = "// fixture\nweft 1\ncanvas 4 2\nfill 0 0 4 2 #2030AB\nemit 0\n";
    let check = run("check", source);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(String::from_utf8_lossy(&check.stdout).contains("valid"));
    let dump = run("dump", source);
    assert!(
        dump.status.success(),
        "{}",
        String::from_utf8_lossy(&dump.stderr)
    );
    assert_eq!(dump.stdout, canonical.as_bytes());
}

#[test]
fn invalid_source_and_plan_fail() {
    let source = "weft 1\ncanvas 3 2\nfill 0 0 4 1 #ffffff\nemit 0\n";
    let result = run("check", source);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("OutOfBounds"));

    let source = "weft 1\ncanvas 3 2\nno_such_op\n";
    let result = run("dump", source);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains(":3:1:"));
    assert!(result.stdout.is_empty());
}

#[test]
fn large_source_fails_before_parsing() {
    let source = vec![b' '; vvf_decoder::weft::source::MAX_SOURCE_BYTES + 1];
    let result = run("check", source);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("source exceeds"));
}
