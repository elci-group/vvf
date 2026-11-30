#![cfg(feature = "distributed")]
use vvf_execution::thermal::{
    ResourceTelemetry as T, ThermalPolicy, WorkerGovernor, WorkerState as S,
};

fn policy() -> ThermalPolicy {
    ThermalPolicy {
        burst_ms: 100,
        recovery_ms: 50,
        min_thermal_headroom: 0.2,
        max_foreground_pressure: 0.8,
    }
}
fn good() -> T {
    T {
        thermal_headroom: Some(0.8),
        foreground_pressure: Some(0.2),
    }
}

#[test]
fn unknown_or_out_of_range_telemetry_fails_closed() {
    let mut g = WorkerGovernor::new(policy(), 0).unwrap();
    assert_eq!(g.update(1, T::default()).unwrap(), S::Standby);
    assert!(!g.begin_task(2, good()).unwrap());
    assert_eq!(
        g.update(
            3,
            T {
                thermal_headroom: Some(f64::NAN),
                ..good()
            }
        )
        .unwrap(),
        S::Standby
    );
    assert_eq!(
        g.update(
            4,
            T {
                foreground_pressure: Some(0.9),
                ..good()
            }
        )
        .unwrap(),
        S::Standby
    );
    assert_eq!(g.update(5, good()).unwrap(), S::Available);
    assert!(g.begin_task(6, good()).unwrap());
}

#[test]
fn burst_boundary_enters_recovery_until_cooldown_completes() {
    let mut g = WorkerGovernor::new(policy(), 0).unwrap();
    assert_eq!(g.update(0, good()).unwrap(), S::Available);
    assert!(g.begin_task(10, good()).unwrap());
    assert_eq!(g.update(109, good()).unwrap(), S::Executing);
    assert_eq!(g.update(110, good()).unwrap(), S::Draining);
    assert!(!g.begin_task(159, good()).unwrap());
    assert_eq!(g.update(160, good()).unwrap(), S::Draining);
    assert!(!g.begin_task(160, good()).unwrap());
    assert_eq!(g.finish_task(160).unwrap(), S::Recovering);
    assert_eq!(g.update(209, good()).unwrap(), S::Recovering);
    assert_eq!(g.update(210, good()).unwrap(), S::Available);
    assert!(g.begin_task(210, good()).unwrap());
}

#[test]
fn pressure_change_stops_new_work_and_drain_finishes_current_task() {
    let mut g = WorkerGovernor::new(policy(), 0).unwrap();
    g.update(0, good()).unwrap();
    g.begin_task(1, good()).unwrap();
    assert_eq!(
        g.update(
            2,
            T {
                foreground_pressure: Some(0.95),
                ..good()
            }
        )
        .unwrap(),
        S::Draining
    );
    assert!(!g.begin_task(3, good()).unwrap());
    assert_eq!(g.finish_task(4).unwrap(), S::Standby);
    assert_eq!(g.update(5, good()).unwrap(), S::Available);
    g.begin_task(6, good()).unwrap();
    assert_eq!(g.request_drain(7).unwrap(), S::Draining);
    assert_eq!(g.request_drain(7).unwrap(), S::Draining);
    assert_eq!(g.update(7, good()).unwrap(), S::Draining);
    assert_eq!(g.finish_task(8).unwrap(), S::Standby);
}

#[test]
fn invalid_policies_clock_reversal_and_recovery_overflow_fail() {
    for p in [
        ThermalPolicy {
            burst_ms: 0,
            ..policy()
        },
        ThermalPolicy {
            recovery_ms: 0,
            ..policy()
        },
        ThermalPolicy {
            min_thermal_headroom: f64::NAN,
            ..policy()
        },
        ThermalPolicy {
            max_foreground_pressure: 1.1,
            ..policy()
        },
    ] {
        assert!(WorkerGovernor::new(p, 0).is_err());
    }
    let mut g = WorkerGovernor::new(
        ThermalPolicy {
            burst_ms: 1,
            ..policy()
        },
        u64::MAX - 1,
    )
    .unwrap();
    g.update(u64::MAX - 1, good()).unwrap();
    g.begin_task(u64::MAX - 1, good()).unwrap();
    assert!(g.update(u64::MAX, good()).is_err());
    assert_eq!(g.state(), S::Executing);
    assert!(g.finish_task(u64::MAX).is_err());
    assert_eq!(g.state(), S::Executing);
}

#[test]
fn explicit_drain_without_active_work_returns_to_standby() {
    let mut g = WorkerGovernor::new(policy(), 0).unwrap();
    g.update(1, good()).unwrap();
    assert_eq!(g.request_drain(2).unwrap(), S::Standby);
    assert_eq!(g.update(3, good()).unwrap(), S::Standby);
}
