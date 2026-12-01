#![cfg(feature = "mesut")]
use vvf_core::Error;
use vvf_execution::{pool, ReadyJob, ResourceEstimate};

const ESTIMATE: ResourceEstimate = ResourceEstimate {
    bytes: 4096,
    work: 100_000,
};

#[test]
fn heterogeneous_lanes_deliver_typed_ordered_results() {
    let pool = pool().unwrap();
    let compute = pool
        .run(vec![ReadyJob::compute(
            "vvf.test-compute",
            ESTIMATE,
            |_| Ok(7),
        )])
        .unwrap();
    let asynchronous = pool
        .run(vec![ReadyJob::asynchronous(
            "vvf.test-read",
            ESTIMATE,
            async { Ok(8) },
        )])
        .unwrap();
    let blocking = pool
        .run(vec![ReadyJob::blocking("vvf.test-store", ESTIMATE, |_| {
            Ok(9)
        })])
        .unwrap();
    assert_eq!([compute, asynchronous, blocking].concat(), [7, 8, 9]);
    assert!(pool.runtime_state().total_completed >= 3);
}

#[test]
fn typed_failure_and_panics_are_drained_and_pool_remains_usable() {
    let pool = pool().unwrap();
    let failed = pool.run(vec![ReadyJob::<()>::compute(
        "vvf.test-fail",
        ESTIMATE,
        |_| Err(Error::Invalid("original codec error")),
    )]);
    assert_eq!(failed, Err(Error::Invalid("original codec error")));
    let panic = pool.run(vec![ReadyJob::<()>::compute(
        "vvf.test-panic",
        ESTIMATE,
        |_| panic!("deliberate worker failure"),
    )]);
    assert!(panic.is_err());
    assert_eq!(
        pool.run(vec![ReadyJob::compute("vvf.test-reuse", ESTIMATE, |_| Ok(
            11
        ))])
        .unwrap(),
        [11]
    );
}

#[test]
fn concurrent_callers_wait_for_admission_instead_of_losing_work() {
    let threads: Vec<_> = (0..16)
        .map(|value| {
            std::thread::spawn(move || {
                pool()
                    .unwrap()
                    .run(vec![ReadyJob::compute(
                        "vvf.test-admission",
                        ESTIMATE,
                        move |_| Ok(value),
                    )])
                    .unwrap()[0]
            })
        })
        .collect();
    for (value, thread) in threads.into_iter().enumerate() {
        assert_eq!(thread.join().unwrap(), value);
    }
}

#[test]
fn nested_application_tokio_runtime_does_not_deadlock_or_panic() {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            assert_eq!(
                pool()
                    .unwrap()
                    .run(vec![ReadyJob::compute(
                        "vvf.test-nested",
                        ESTIMATE,
                        |_| Ok(3)
                    )])
                    .unwrap(),
                [3]
            );
        });
}
