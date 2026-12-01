use vvf_execution::{MemoryBudget, ResourceEstimate};

#[test]
fn competing_operations_share_one_ceiling_and_failures_release_reservations() {
    let budget = MemoryBudget::new(1000);
    let mut encode = budget.reserve(600).unwrap();
    let decode = budget.reserve(300).unwrap();
    assert!(encode.resize(800).is_err());
    assert_eq!(budget.usage(), (900, 900));
    drop(decode);
    encode.resize(800).unwrap();
    assert!(budget.reserve(201).is_err());
    drop(encode);
    assert_eq!(budget.usage(), (0, 900));
    assert!(budget.reserve(usize::MAX).is_err());
}

#[test]
fn expensive_sections_reduce_admitted_concurrency() {
    let budget = MemoryBudget::new(1000);
    let resident = budget.reserve(200).unwrap();
    let cheap = resident.capacity(
        ResourceEstimate {
            bytes: 100,
            work: 100_000,
        },
        8,
        8,
    );
    let costly = resident.capacity(
        ResourceEstimate {
            bytes: 600,
            work: 100_000,
        },
        8,
        8,
    );
    assert!(cheap >= costly);
    assert_eq!(costly, 1);
    assert_eq!(
        resident.capacity(
            ResourceEstimate {
                bytes: 900,
                work: 100_000
            },
            8,
            8
        ),
        0
    );
}
