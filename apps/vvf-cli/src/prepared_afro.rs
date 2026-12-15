// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Default AFRO host: live host/cgroup/PSI admission and resumable residency.
use super::{io_error, EnvelopeSettings, FileDecoder};
use std::io::Write;
use std::time::Instant;
use vvf_core::{Error, Limits, Rgb};
use vvf_execution::afro::{Controller, FrameRequest, MemoryPolicy, Observation};
use vvf_execution::dme::{Class, Envelope, Governor, HostSnapshot, Policy, Pressure};

struct PreparedAfro<'a, W> {
    controller: &'a mut Controller,
    output: &'a mut W,
    pending: Option<FrameRequest>,
    started: Instant,
    epoch: Instant,
    sampled: Instant,
    snapshot: HostSnapshot,
    memory: MemoryPolicy,
    envelope: Envelope,
    base_batch: u32,
    frame_bytes: u64,
    ceiling: u64,
    prepared: bool,
    requests: u32,
    increases: u32,
    decreases: u32,
    end: u32,
    next_dispatch: Instant,
}

impl<W: Write> PreparedAfro<'_, W> {
    fn pace(&self) {
        std::thread::sleep(self.next_dispatch.saturating_duration_since(Instant::now()));
    }

    fn sample(&mut self) {
        if self.sampled.elapsed() >= std::time::Duration::from_millis(250) {
            self.snapshot = HostSnapshot::observe();
            self.sampled = Instant::now();
        }
    }
}

impl<W: Write> vvf_decoder::prepared::BatchSink for PreparedAfro<'_, W> {
    fn request(&mut self, start: u32, boundary: u32) -> Result<u32, Error> {
        if self.pending.is_some() || self.controller.next_tick() != start {
            return Err(Error::Invalid("AFRO prepared cursor"));
        }
        self.pace();
        self.sample();
        if !self.prepared
            && [self.snapshot.mem_available, self.snapshot.cgroup_room()]
                .into_iter()
                .flatten()
                .any(|room| {
                    room < self
                        .frame_bytes
                        .saturating_add(super::STREAM_BUFFER_BYTES as u64)
                })
        {
            return Err(Error::Limit(
                "AFRO memory cannot admit even one output frame",
            ));
        }
        let limit = if self.memory.pressure(&self.snapshot) >= Pressure::Amber {
            1
        } else {
            self.base_batch
        };
        self.controller.set_batch_limit(limit)?;
        let request = self
            .controller
            .request(boundary)?
            .ok_or(Error::Invalid("AFRO stopped before end of stream"))?;
        self.pending = Some(request);
        self.started = Instant::now();
        Ok(request.end())
    }

    fn frame(&mut self, _tick: u32, pixels: &[Rgb]) -> Result<(), Error> {
        self.output
            .write_all(pixels.as_flattened())
            .map_err(io_error)
    }

    fn complete(&mut self, start: u32, end: u32) -> Result<(), Error> {
        let request = self
            .pending
            .take()
            .ok_or(Error::Invalid("AFRO prepared batch"))?;
        if (request.start(), request.end()) != (start, end) {
            return Err(Error::Invalid("AFRO prepared batch boundary"));
        }
        self.output.flush().map_err(io_error)?;
        self.sample();
        // A contraction signals backoff once. Already-serial work cannot
        // shed more residency by repeatedly collapsing its cadence to 1 fps.
        let pressure = self.prepared
            && (self.memory.pressure(&self.snapshot) >= Pressure::Red
                || self.envelope.report().debt > 0);
        self.controller.complete(
            request,
            Observation {
                service_time: self.started.elapsed(),
                pressure,
            },
        )?;
        self.requests += 1;
        self.increases += u32::from(self.controller.target_fps() > request.fps());
        self.decreases += u32::from(self.controller.target_fps() < request.fps());
        if end < self.end {
            self.next_dispatch = self.started + request.interval();
        }
        Ok(())
    }

    fn retain_preparation(&mut self, _next: u32, needed: u64, active: bool) -> bool {
        // Low-residency pacing happens after the old session has released
        // its state and before the next window's admission sample.
        if !active {
            self.pace();
        }
        self.sample();
        self.memory.retain(
            &self.snapshot,
            self.epoch.elapsed(),
            needed,
            active,
            self.envelope.report().debt > 0,
        )
    }

    fn prepared_state(&mut self, active: bool) {
        self.prepared = active;
    }

    fn allocation_limit(&mut self, prepared: bool) -> Option<usize> {
        self.sample();
        let fresh = self.memory.admission_limit(&self.snapshot);
        let bytes = if prepared {
            fresh.min(self.envelope.report().target)
        } else {
            // Minimum forward progress may exceed a contracted soft target,
            // but never its declared ceiling or half known hard headroom.
            let room = [self.snapshot.mem_available, self.snapshot.cgroup_room()]
                .into_iter()
                .flatten()
                .min();
            room.map(|bytes| bytes / 2)
                .unwrap_or(fresh)
                .min(self.ceiling)
        };
        Some(usize::try_from(bytes).unwrap_or(usize::MAX))
    }

    fn cancel_request(&mut self) -> Result<(), Error> {
        self.prepared = false;
        self.memory.contract();
        if let Some(request) = self.pending.take() {
            self.controller.cancel(request)?;
        }
        Ok(())
    }
}

pub(super) fn decode(
    decoder: &mut FileDecoder,
    controller: &mut Controller,
    output: &mut impl Write,
    window: Option<u32>,
    range: (u32, u32),
    settings: Option<EnvelopeSettings>,
    limits: &Limits,
) -> Result<(), Error> {
    let initial_fps = controller.target_fps();
    let report_memory = settings.is_some();
    let settings = settings.unwrap_or(EnvelopeSettings {
        policy: Policy {
            ceiling: limits.max_output_bytes as u64,
            start: limits.max_output_bytes as u64,
            ..Policy::default()
        },
        log: None,
    });
    let log = settings
        .log
        .as_ref()
        .map(|path| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map(|file| Box::new(file) as Box<dyn Write + Send>)
                .map_err(io_error)
        })
        .transpose()?;
    let envelope = Envelope::new(0);
    let governor = Governor::start(envelope.clone(), settings.policy, log);
    let _output_lease = envelope.lease(Class::Output, super::STREAM_BUFFER_BYTES as u64);
    let epoch = Instant::now();
    let mut host = PreparedAfro {
        ceiling: settings.policy.ceiling,
        frame_bytes: u64::from(decoder.plan().width) * u64::from(decoder.plan().height) * 3,
        base_batch: controller.batch_limit(),
        controller,
        output,
        pending: None,
        started: epoch,
        epoch,
        sampled: epoch,
        snapshot: HostSnapshot::observe(),
        memory: MemoryPolicy::new(settings.policy),
        envelope: envelope.clone(),
        prepared: false,
        requests: 0,
        increases: 0,
        decreases: 0,
        end: range.1,
        next_dispatch: epoch,
    };
    decoder.set_envelope(Some(envelope.clone()));
    let decoded = decoder.decode_adaptive(range.0, range.1, window.unwrap_or(u32::MAX), &mut host);
    // Detach accounting on both success and reported errors.
    decoder.set_envelope(None);
    drop(governor);
    let stats = decoded?;
    eprintln!("afro_frames={} requests={} initial_fps={} final_fps={} increases={} decreases={} preparation=adaptive prepared_sessions={} releases={} capacity_fallbacks={} serial_frames={}",
        stats.frames, host.requests, initial_fps, host.controller.target_fps(), host.increases, host.decreases,
        stats.prepared_sessions, stats.releases, stats.capacity_fallbacks, stats.serial_frames);
    drop((host, _output_lease));
    if report_memory {
        eprintln!("{}", envelope.report());
    }
    Ok(())
}
