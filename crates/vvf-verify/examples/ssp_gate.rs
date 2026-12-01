// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Phase A economic gate for SSP cross-shot sharing
//! (`vvf_verify::ssp_corpus`), a thin CLI over the in-process harness.
//!
//! ```text
//! cargo run --release -p vvf-verify --example ssp_gate -- gate ssp-broadcast
//! ```
//!
//! `gate NAME` measures one of the four gate corpora (`ssp-broadcast`,
//! `ssp-slides`, `ssp-mixed`, `ssp-independent`) with the real version 13
//! samples coder and prints the gate TSV on stdout: per-shot rows
//! (`shot today intra primed_two_call primed_impl admitted foundation`)
//! followed by the keyed totals and gate verdicts.
use vvf_verify::ssp_corpus::{gate_report, gate_tsv, CORPORA};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result: Res<()> = match args.as_slice() {
        [gate, name] if gate == "gate" => gate_report(name)
            .map(|report| print!("{}", gate_tsv(&report)))
            .map_err(Into::into),
        _ => Err(format!("usage: ssp_gate gate NAME (one of {})", CORPORA.join(", ")).into()),
    };
    if let Err(error) = result {
        eprintln!("ssp_gate: {error}");
        std::process::exit(1);
    }
}
