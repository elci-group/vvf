// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Sender and receiver cost. Energy is recorded only when the platform exposes it.

use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Telemetry {
    pub wall_ms: f64,
    pub cpu_ms: Option<f64>,
    pub peak_rss_kb: Option<u64>,
    pub audio_seconds: f64,
    pub real_time_factor: Option<f64>,
    pub first_packet_us: Option<u64>,
    pub packet_p95_us: Option<u64>,
    pub packet_p99_us: Option<u64>,
    pub packet_count: u64,
    pub energy_uj: Option<u64>,
    pub analysis_us: u64,
    pub role: &'static str,
}

pub struct Clock {
    start: Instant,
    cpu_start: Option<u64>,
    energy_start: Option<u64>,
    rss: u64,
}

impl Clock {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            cpu_start: cpu_ticks(),
            energy_start: rapl_uj(),
            rss: rss_kb().unwrap_or(0),
        }
    }

    pub fn sample_rss(&mut self) {
        if let Some(rss) = rss_kb() {
            self.rss = self.rss.max(rss);
        }
    }

    pub fn finish(
        mut self,
        role: &'static str,
        audio_seconds: f64,
        packet_us: &[u32],
        analysis_us: u64,
    ) -> Telemetry {
        self.sample_rss();
        let wall_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        let cpu_ms = self
            .cpu_start
            .and_then(|start| cpu_ticks().map(|end| ticks_to_ms(end.saturating_sub(start))));
        let energy_uj = match (self.energy_start, rapl_uj()) {
            (Some(start), Some(end)) => Some(end.saturating_sub(start)),
            _ => None,
        };
        let real_time_factor =
            (audio_seconds > 0.0 && wall_ms > 0.0).then_some((wall_ms / 1000.0) / audio_seconds);
        Telemetry {
            wall_ms,
            cpu_ms,
            peak_rss_kb: (self.rss > 0).then_some(self.rss),
            audio_seconds,
            real_time_factor,
            first_packet_us: packet_us.first().map(|v| u64::from(*v)),
            packet_p95_us: percentile(packet_us, 0.95),
            packet_p99_us: percentile(packet_us, 0.99),
            packet_count: packet_us.len() as u64,
            energy_uj,
            analysis_us,
            role,
        }
    }
}

fn percentile(values: &[u32], fraction: f64) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted
        .get(index.min(sorted.len() - 1))
        .map(|v| u64::from(*v))
}

fn ticks_to_ms(ticks: u64) -> f64 {
    // Linux USER_HZ is 100 on this class of kernel. The figure is CPU time, not wall time.
    ticks as f64 * 10.0
}

fn cpu_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let end = stat.rfind(')')?;
    let fields: Vec<&str> = stat[end + 2..].split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime.saturating_add(stime))
}

fn rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn rapl_uj() -> Option<u64> {
    std::fs::read_to_string("/sys/class/powercap/intel-rapl:0/energy_uj")
        .ok()?
        .trim()
        .parse()
        .ok()
}
