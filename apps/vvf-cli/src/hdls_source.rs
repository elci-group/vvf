// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Opt-in source HDLS candidate; preserves the already selected full-file baseline.
use super::{Held, Ledger, SourceInput, STREAM_BUFFER_BYTES};
use vvf_compiler::hdls_scoped::{ScopePolicy, ScopedSourceBuilder};
use vvf_compiler::hdls_source::HybridSourceBuilder;
use vvf_container::hdls::{encode_hybrid, encode_scoped, parse_hybrid, parse_scoped};
use vvf_core::{Error, Limits, Rgb};

pub(super) fn enabled(args: &[String]) -> bool {
    args.iter().any(|a| a == "--hdls-source") && !args.iter().any(|a| a == "--no-hdls")
}

/// Conditional dot scopes (ARG-HDLS Phase 2) unless `--no-hdls-scopes`.
pub(super) fn scopes(args: &[String]) -> bool {
    !args.iter().any(|a| a == "--no-hdls-scopes")
}

/// Builder outcome counts shared by both builders, for the report.
struct Stats {
    persistent: usize,
    scoped: usize,
    dynamic: usize,
    promotions: usize,
    peak_bytes: usize,
    work_units: usize,
}

struct Candidate {
    bytes: Vec<u8>,
    stats: Stats,
    _allocation: Held,
}

/// Either source builder, fed the same frames.
enum Builder {
    Plain(HybridSourceBuilder),
    Scoped(ScopedSourceBuilder),
}

fn candidate(
    input: SourceInput<'_>,
    expected_digest: [u8; 32],
    reference_bytes: usize,
    ledger: &Ledger,
    max_work: usize,
    scopes: bool,
) -> Result<Option<Candidate>, Error> {
    let mut ingest = ledger.reserve(STREAM_BUFFER_BYTES, "memory budget: HDLS source stream")?;
    let mut stream = input.open(&ledger.stage())?;
    let info = stream.info();
    let frame_bytes = info
        .pixels()
        .checked_mul(std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("HDLS source frame bytes"))?;
    ingest.grow(
        frame_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(STREAM_BUFFER_BYTES))
            .ok_or(Error::Limit("HDLS source buffers"))?,
        "memory budget: HDLS source buffers",
    )?;
    let stage = ledger.stage();
    let limits = Limits {
        max_work: stage.max_work.min(max_work),
        ..stage
    };
    let mut builder = if scopes {
        Builder::Scoped(ScopedSourceBuilder::new(
            info.width,
            info.height,
            info.timebase_num,
            info.timebase_den,
            info.frame_count,
            ScopePolicy::default(),
            limits,
        )?)
    } else {
        Builder::Plain(HybridSourceBuilder::new(
            info.width,
            info.height,
            info.timebase_num,
            info.timebase_den,
            info.frame_count,
            limits,
        )?)
    };
    let mut frame = Vec::new();
    for _ in 0..info.frame_count {
        if !stream.read_frame(&mut frame)? {
            return Err(Error::Invalid("HDLS source length"));
        }
        match &mut builder {
            Builder::Plain(builder) => builder.push_frame(&frame)?,
            Builder::Scoped(builder) => builder.push_frame(&frame)?,
        }
    }
    if stream.finish()? != expected_digest {
        return Err(Error::Invalid("source changed during HDLS discovery"));
    }
    drop(frame);
    drop(ingest);
    let (bytes, stats) = match builder {
        Builder::Plain(builder) => {
            let compiled = builder.finish()?;
            let field_bytes = compiled.field.allocation_bytes()?;
            let _field = ledger.reserve(field_bytes, "memory budget: HDLS field")?;
            let bytes = encode_hybrid(&compiled.field, &ledger.stage())?;
            if bytes.len() < reference_bytes
                && parse_hybrid(&bytes, &ledger.stage())? != compiled.field
            {
                return Err(Error::Invalid("HDLS source reconstruction"));
            }
            let s = compiled.stats;
            let stats = Stats {
                persistent: s.persistent_pixels,
                scoped: 0,
                dynamic: s.dynamic_pixels,
                promotions: 0,
                peak_bytes: s.peak_bytes,
                work_units: s.work_units,
            };
            (bytes, stats)
        }
        Builder::Scoped(builder) => {
            let compiled = builder.finish()?;
            let field_bytes = compiled.field.allocation_bytes()?;
            let _field = ledger.reserve(field_bytes, "memory budget: HDLS field")?;
            let bytes = encode_scoped(&compiled.field, &ledger.stage())?;
            if bytes.len() < reference_bytes
                && parse_scoped(&bytes, &ledger.stage())? != compiled.field
            {
                return Err(Error::Invalid("HDLS source reconstruction"));
            }
            let s = compiled.stats;
            let stats = Stats {
                persistent: s.persistent_pixels,
                scoped: s.scoped_pixels,
                dynamic: s.dynamic_pixels,
                promotions: s.promotions,
                peak_bytes: s.peak_bytes,
                work_units: s.work_units,
            };
            (bytes, stats)
        }
    };
    if bytes.len() >= reference_bytes {
        return Ok(None);
    }
    let allocation = ledger.reserve(bytes.capacity(), "memory budget: HDLS candidate")?;
    Ok(Some(Candidate {
        bytes,
        stats,
        _allocation: allocation,
    }))
}

pub(super) fn select(
    input: SourceInput<'_>,
    digest: [u8; 32],
    reference: Vec<u8>,
    ledger: &Ledger,
    max_work: usize,
    scopes: bool,
) -> Result<Vec<u8>, Error> {
    ledger.boundary("hdls-source");
    match candidate(input, digest, reference.len(), ledger, max_work, scopes) {
        Ok(Some(candidate)) => {
            println!("hdls_source=selected reference_bytes={} selected_bytes={} persistent_dots={} scoped_dots={} pixel_lines={} promotions={} builder_peak_bytes={} builder_work={}",
                reference.len(), candidate.bytes.len(), candidate.stats.persistent,
                candidate.stats.scoped, candidate.stats.dynamic, candidate.stats.promotions,
                candidate.stats.peak_bytes, candidate.stats.work_units);
            Ok(candidate.bytes)
        }
        Ok(None) => {
            println!(
                "hdls_source=retained reason=no-complete-file-improvement reference_bytes={}",
                reference.len()
            );
            Ok(reference)
        }
        Err(Error::Limit(limit)) => {
            println!(
                "hdls_source=retained reason=resource-limit limit={limit:?} reference_bytes={}",
                reference.len()
            );
            Ok(reference)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_source_digest_is_rejected_before_candidate_admission() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "vvf-source-digest-{}-{nonce}.rgbv",
            std::process::id()
        ));
        let video = vvf_core::Video {
            width: 2,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frames: vec![vec![[1; 3], [2; 3]]; 3],
        };
        let limits = Limits::default();
        let bytes = vvf_verify::source_encode(&video, &limits).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let ledger = Ledger::new(None, limits);
        let result = candidate(
            SourceInput::File(path.to_str().unwrap()),
            [0; 32],
            usize::MAX,
            &ledger,
            limits.max_work,
            true,
        );
        assert!(matches!(
            result,
            Err(Error::Invalid("source changed during HDLS discovery"))
        ));
        std::fs::remove_file(path).unwrap();
    }
}
