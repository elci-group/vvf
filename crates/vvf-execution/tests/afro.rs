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
