use crate::{protocol::*, sandbox};
use serde::Serialize;
use std::time::Instant;
use vvf_core::{Error, Rgb};

#[derive(Debug, Serialize)]
pub struct Measurement {
    pub task_id: String,
    pub pixels: usize,
    pub matching_channels: usize,
    pub total_channels: usize,
    pub exact: bool,
    pub execution_ns: u128,
    pub reference_ns: u128,
    pub comparison_ns: u128,
    pub validation: &'static str,
    pub live_accelerator_eligible: bool,
}

pub fn verify(
    task: &Task,
    candidate: &Candidate,
    base: Option<&[Rgb]>,
) -> Result<Measurement, Error> {
    let start = Instant::now();
    let output = sandbox::execute(task, candidate, base)?;
    let execution_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let expected = task.oracle()?;
    let reference_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let matching_channels = output
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
        .filter(|(a, b)| a == b)
        .count();
    let comparison_ns = start.elapsed().as_nanos();
    Ok(Measurement {
        task_id: task.id.clone(),
        pixels: expected.len(),
        matching_channels,
        total_channels: expected.len() * 3,
        exact: output == expected,
        execution_ns,
        reference_ns,
        comparison_ns,
        validation: "V2_full_canonical_decode",
        live_accelerator_eligible: false,
    })
}
