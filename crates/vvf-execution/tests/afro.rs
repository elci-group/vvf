// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::time::Duration;
use vvf_execution::afro::{Controller, Observation, GLOBAL_MAX_FPS};

fn sample(millis: u64, pressure: bool) -> Observation {
    Observation {
        service_time: Duration::from_millis(millis),
        pressure,
    }
}

#[test]
fn respects_both_caps_and_contiguous_bounded_ranges() {
    for (device, expected) in [(60, 60), (800, GLOBAL_MAX_FPS)] {
        let mut host = Controller::new(97, 1000, device, 7).unwrap();
        let mut cursor = 0;
        let mut total_interval = Duration::ZERO;
        while let Some(request) = host.request(((cursor / 13) + 1) * 13).unwrap() {
            assert_eq!(request.start(), cursor);
            assert_eq!(request.fps(), expected);
            assert!(request.frames() <= 7);
            assert!(request.end() <= ((cursor / 13) + 1) * 13);
            assert!(host.request(97).is_err());
            total_interval += request.interval();
            cursor = request.end();
            host.complete(request, sample(1, false)).unwrap();
        }
        assert_eq!(cursor, 97);
        assert!(total_interval.as_nanos() * u128::from(expected) >= 97_000_000_000);
    }
}

#[test]
fn adapts_up_with_hysteresis_and_down_under_load() {
    let mut host = Controller::new(10_000, 24, 108, 64).unwrap();
    for i in 0..3 {
        let request = host.request(10_000).unwrap().unwrap();
        host.complete(request, sample(10, false)).unwrap();
        assert_eq!(host.target_fps(), if i < 2 { 24 } else { 30 });
    }
    let request = host.request(10_000).unwrap().unwrap();
    host.complete(request, sample(250, false)).unwrap();
    assert_eq!(host.target_fps(), 9);
    let request = host.request(10_000).unwrap().unwrap();
    host.complete(request, sample(1, true)).unwrap();
    assert_eq!(host.target_fps(), 6);
    for _ in 0..100 {
        let request = host.request(10_000).unwrap().unwrap();
        host.complete(request, sample(1, false)).unwrap();
    }
    assert_eq!(host.target_fps(), 108);
}

#[test]
fn cancels_without_skipping_and_ignores_stale_completions() {
    let mut host = Controller::new(8, 24, 120, 4).unwrap();
    assert!(host.request(0).is_err());
    let first = host.request(8).unwrap().unwrap();
    host.cancel(first).unwrap();
    let retry = host.request(8).unwrap().unwrap();
    assert_eq!(first.start(), retry.start());
    assert_eq!(first.end(), retry.end());
    assert_ne!(first, retry);
    assert!(host.complete(first, sample(1, false)).is_err());
    assert_eq!(host.next_tick(), 0);
    host.complete(retry, sample(1, false)).unwrap();
    assert_eq!(host.next_tick(), retry.end());
}

#[test]
fn rejects_zero_parameters_and_has_a_one_fps_floor() {
    assert!(Controller::new(0, 1, 1, 1).is_err());
    assert!(Controller::new(1, 0, 1, 1).is_err());
    assert!(Controller::new(1, 1, 0, 1).is_err());
    assert!(Controller::new(1, 1, 1, 0).is_err());
    let mut host = Controller::new(3, 1, 480, 3).unwrap();
    let request = host.request(3).unwrap().unwrap();
    host.complete(
        request,
        Observation {
            service_time: Duration::MAX,
            pressure: false,
        },
    )
    .unwrap();
    assert_eq!(host.target_fps(), 1);
}

#[test]
fn ranges_and_dynamic_batch_limits_keep_exact_ticks() {
    let mut host = Controller::new_range(17, 24, 80, 80, 4).unwrap();
    assert_eq!(host.next_tick(), 17);
    assert!(host.set_batch_limit(0).is_err());
    let request = host.request(24).unwrap().unwrap();
    assert!(host.set_batch_limit(1).is_err());
    host.complete(request, sample(1, false)).unwrap();
    host.set_batch_limit(1).unwrap();
    while let Some(request) = host.request(24).unwrap() {
        assert_eq!(request.frames(), 1);
        host.complete(request, sample(1, false)).unwrap();
    }
    assert_eq!(host.next_tick(), 24);
    assert!(Controller::new_range(4, 4, 24, 24, 1).is_err());
}

fn green_memory() -> vvf_execution::dme::HostSnapshot {
    use vvf_execution::dme::{HostSnapshot, GIB};
    HostSnapshot {
        mem_total: Some(8 * GIB),
        mem_available: Some(4 * GIB),
        ..HostSnapshot::default()
    }
}

#[test]
fn memory_contraction_is_immediate_recovery_waits_and_does_not_double_charge() {
    use vvf_execution::{
        afro::MemoryPolicy,
        dme::{Policy, GIB, MIB},
    };
    let mut memory = MemoryPolicy::new(Policy::fixed(3 * GIB));
    let mut host = green_memory();
    assert!(memory.retain(&host, Duration::ZERO, 512 * MIB, false, false));
    host.mem_available = Some(2 * GIB);
    // This resident window need not fit a second time in available memory.
    assert!(memory.retain(&host, Duration::from_secs(1), 2 * GIB, true, false));
    host.mem_available = Some(100 * MIB);
    assert!(!memory.retain(&host, Duration::from_secs(2), 512 * MIB, true, false));
    host = green_memory();
    assert!(!memory.retain(&host, Duration::from_secs(3), 512 * MIB, false, false));
    assert!(!memory.retain(&host, Duration::from_secs(12), 512 * MIB, false, false));
    assert!(memory.retain(&host, Duration::from_secs(13), 512 * MIB, false, false));
    assert!(!memory.retain(&host, Duration::from_secs(14), 512 * MIB, true, true));
}

#[test]
fn cgroup_psi_capacity_and_missing_sensors_are_handled() {
    use vvf_execution::{
        afro::MemoryPolicy,
        dme::{HostSnapshot, Policy, GIB, MIB},
    };
    let mut host = green_memory();
    host.cgroup_max = Some(GIB);
    host.cgroup_current = Some(GIB - 32 * MIB);
    assert!(!MemoryPolicy::new(Policy::fixed(GIB)).retain(&host, Duration::ZERO, MIB, true, false));
    host = green_memory();
    host.psi_some_avg10 = Some(10.0);
    assert!(!MemoryPolicy::new(Policy::fixed(GIB)).retain(&host, Duration::ZERO, MIB, true, false));
    host = green_memory();
    host.psi_full_avg10 = Some(10.0);
    assert!(!MemoryPolicy::new(Policy::fixed(GIB)).retain(&host, Duration::ZERO, MIB, true, false));
    let unknown = HostSnapshot::default();
    assert!(MemoryPolicy::new(Policy::fixed(GIB)).retain(
        &unknown,
        Duration::ZERO,
        MIB,
        false,
        false
    ));
    assert!(!MemoryPolicy::new(Policy::fixed(GIB)).retain(
        &unknown,
        Duration::ZERO,
        2 * GIB,
        false,
        false
    ));
}

#[test]
fn memory_recovery_resets_on_amber_and_capacity_refusal() {
    use vvf_execution::{
        afro::MemoryPolicy,
        dme::{Policy, GIB, MIB},
    };
    let mut policy = MemoryPolicy::new(Policy::fixed(GIB));
    policy.contract();
    let green = green_memory();
    assert!(!policy.retain(&green, Duration::from_secs(1), MIB, false, false));
    let mut amber = green;
    amber.psi_some_avg10 = Some(1.0);
    let mut cold = MemoryPolicy::new(Policy::fixed(GIB));
    assert!(cold.retain(&amber, Duration::ZERO, MIB, false, false));

    assert!(!policy.retain(&amber, Duration::from_secs(9), MIB, false, false));
    assert!(!policy.retain(&green, Duration::from_secs(10), MIB, false, false));
    assert!(!policy.retain(&green, Duration::from_secs(19), MIB, false, false));
    assert!(policy.retain(&green, Duration::from_secs(20), MIB, false, false));
}
