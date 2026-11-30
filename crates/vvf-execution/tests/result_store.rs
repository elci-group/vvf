#![cfg(feature = "distributed")]
use vvf_execution::result_store::ResultStore;

#[test]
fn out_of_order_results_drain_once_in_canonical_order() {
    let mut store = ResultStore::new(&[9, 3, 5], 3, 10, 30).unwrap();
    store.insert_verified(5, vec![5]).unwrap();
    store.insert_verified(3, vec![3]).unwrap();
    assert!(store.pop_next().is_none());
    assert!(!store.insert_verified(3, vec![99]).unwrap());
    store.insert_verified(9, vec![9]).unwrap();
    for id in [9, 3, 5] {
        assert_eq!(store.pop_next(), Some((id, vec![id as u8])));
    }
    assert_eq!(store.retained_bytes(), 0);
    assert!(store.is_drained());
    assert!(!store.insert_verified(9, vec![99]).unwrap());
}

#[test]
fn enforces_capacity_and_retries_without_losing_existing_results() {
    let mut store = ResultStore::new(&[1, 2, 3], 3, 8, 12).unwrap();
    store.insert_verified(1, vec![0; 8]).unwrap();
    assert!(store.insert_verified(2, vec![0; 8]).is_err());
    assert!(store.insert_verified(77, vec![]).is_err());
    let mut spare = Vec::with_capacity(9);
    spare.push(0);
    assert!(store.insert_verified(3, spare).is_err());
    assert_eq!(store.retained_bytes(), 8);
    store.pop_next().unwrap();
    assert!(store.insert_verified(2, vec![0; 8]).unwrap());
    assert!(ResultStore::new(&[], 3, 8, 12).is_err());
    assert!(ResultStore::new(&[1, 1], 3, 8, 12).is_err());
    assert!(ResultStore::new(&[1, 2], 1, 8, 12).is_err());
    assert!(ResultStore::new(&[1], 1, 13, 12).is_err());
}

#[test]
fn suffix_results_cannot_exhaust_space_reserved_for_the_missing_head() {
    let mut store = ResultStore::new(&[1, 2, 3], 3, 8, 12).unwrap();
    store.insert_verified(3, vec![3; 4]).unwrap();
    assert!(store.insert_verified(2, vec![2; 4]).is_err());
    assert!(store.pop_next().is_none());
    // Even the largest permitted head fits after suffix admission.
    store.insert_verified(1, vec![1; 8]).unwrap();
    assert_eq!(store.pop_next().unwrap().0, 1);
    store.insert_verified(2, vec![2; 8]).unwrap();
    assert_eq!(store.pop_next().unwrap().0, 2);
    assert_eq!(store.pop_next().unwrap().0, 3);
    assert!(store.is_drained());
}
