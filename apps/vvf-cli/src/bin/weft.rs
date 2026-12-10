// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Standalone WEFT source checker and canonical-plan dumper.

use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use vvf_decoder::weft::plan::Limits;
use vvf_decoder::weft::source::{parse_source, MAX_SOURCE_BYTES};

const USAGE: &str = "Usage: weft <check|dump> <source.weft>\n\nCheck validates WEFT source. Dump prints its canonical validated plan.";

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    let path = args.next();
    if matches!(
        command.as_deref().and_then(|command| command.to_str()),
        Some("--help" | "-h" | "help")
    ) && path.is_none()
    {
        println!("{USAGE}");
        return Ok(());
    }
    let command = command.as_deref().and_then(|command| command.to_str());
    let Some(path) = path else {
        return Err(USAGE.to_owned());
    };
    if !matches!(command, Some("check" | "dump")) || args.next().is_some() {
        return Err(USAGE.to_owned());
    }

    let label = path.to_string_lossy();
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|file| {
            file.take(MAX_SOURCE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("{label}: {e}"))?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "{label}: source exceeds {MAX_SOURCE_BYTES} byte limit"
        ));
    }
    let source =
        std::str::from_utf8(&bytes).map_err(|e| format!("{label}: source is not UTF-8: {e}"))?;
    let plan = parse_source(source).map_err(|e| format!("{label}:{e}"))?;
    let plan = plan
        .validate(&Limits::default())
        .map_err(|e| format!("{label}: plan validation failed: {e}"))?;
    if command == Some("dump") {
        io::stdout()
            .lock()
            .write_all(plan.dump().as_bytes())
            .map_err(|e| format!("cannot write plan: {e}"))?;
    } else {
        println!("WEFT source is valid");
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
