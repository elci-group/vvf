// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shadow telemetry is an explicit CLI sidecar, never an execution policy.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use vvf_core::{expenditure, Error};

fn identity(path: &str) -> Result<PathBuf, Error> {
    let path = Path::new(path);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(fs::canonicalize(parent)?.join(
        path.file_name()
            .ok_or(Error::Invalid("shadow report path"))?,
    ))
}

pub(crate) fn run(
    args: Vec<String>,
    execute: impl FnOnce(Vec<String>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut path = None;
    let mut capacity = None;
    let mut clean = Vec::with_capacity(args.len());
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--shadow-ledger" => {
                if path.is_some() {
                    return Err(Error::Invalid("duplicate --shadow-ledger"));
                }
                path = Some(
                    iter.next()
                        .filter(|p| !p.starts_with('-'))
                        .ok_or(Error::Invalid("--shadow-ledger requires a new file path"))?,
                );
            }
            "--shadow-events" => {
                if capacity.is_some() {
                    return Err(Error::Invalid("duplicate --shadow-events"));
                }
                capacity = Some(
                    iter.next()
                        .ok_or(Error::Invalid("--shadow-events requires a count"))?
                        .parse::<usize>()
                        .map_err(|_| Error::Invalid("--shadow-events requires a count"))?,
                );
            }
            _ => clean.push(arg),
        }
    }
    let Some(path) = path else {
        if capacity.is_some() {
            return Err(Error::Invalid("--shadow-events requires --shadow-ledger"));
        }
        return execute(clean);
    };
    if !clean
        .first()
        .is_some_and(|c| matches!(c.as_str(), "encode" | "decode" | "verify"))
    {
        return Err(Error::Invalid(
            "shadow ledger supports encode, decode and verify",
        ));
    }
    let report_path = identity(&path)?;
    for pair in clean.windows(2) {
        if matches!(pair[0].as_str(), "-o" | "--snapshot" | "--rank-log")
            && identity(&pair[1])? == report_path
        {
            return Err(Error::Invalid(
                "shadow report must differ from media and snapshot outputs",
            ));
        }
    }
    let ledger = expenditure::Ledger::new(capacity.unwrap_or(4096))?;
    // Exclusive creation protects existing source, output and evidence files.
    let mut report = OpenOptions::new().create_new(true).write(true).open(path)?;
    eprintln!(
        "shadow=enabled collector_payload_bytes={} memory_accounting=separate_telemetry_overhead",
        ledger.retained_bytes()
    );
    let result = {
        let phase = if clean[0] == "encode" { 0 } else { 3 };
        let _context = ledger
            .context()
            .with_address(expenditure::Address {
                phase,
                ..expenditure::Address::default()
            })
            .enter();
        execute(clean)
    };
    let written = ledger.write_jsonl(&mut report).and_then(|()| {
        writeln!(
            report,
            "{{\"type\":\"job\",\"success\":{},\"policy_changed\":false}}",
            result.is_ok()
        )?;
        report.flush()
    });
    match (result, written) {
        (Ok(()), Err(error)) => Err(Error::Io(format!(
            "media operation completed; shadow report failed: {error}"
        ))),
        (Err(error), Err(report_error)) => {
            eprintln!("shadow report also failed: {report_error}");
            Err(error)
        }
        (result, Ok(())) => result,
    }
}
