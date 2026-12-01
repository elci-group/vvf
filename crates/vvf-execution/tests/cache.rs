#![cfg(feature = "distributed")]
use vvf_core::Error;
use vvf_execution::cache::{
    derive_key, Cache, CacheKey, CacheLimits, CacheStats, Fidelity, Namespace, OperationId,
    RetentionPolicy, RetentionReport,
};

fn namespace(seed: u8) -> Namespace {
    let mut bytes = [0u8; 16];
    bytes[0] = seed;
    bytes[15] = seed.wrapping_add(1);
    Namespace(bytes)
}

fn operation() -> OperationId {
    OperationId {
        name: "vvf.test.block-encode",
        version: 3,
    }
}

fn fidelity() -> Fidelity {
    Fidelity {
        max_error: 4,
        lossless: false,
        profile_tag: 11,
    }
}

fn one_digest(seed: u8) -> [u8; 32] {
    let mut digest = [0u8; 32];
    digest[0] = seed;
    digest
}

fn key_for(
    namespace: &Namespace,
    digests: &[[u8; 32]],
    parameters: &[&[u8]],
    fidelity: Fidelity,
) -> CacheKey {
    derive_key(namespace, operation(), digests, parameters, fidelity).unwrap()
}

fn limits() -> CacheLimits {
    CacheLimits {
        max_entries: 4,
        max_value_bytes: 16,
        max_total_bytes: 64,
    }
}

fn policy() -> RetentionPolicy {
    RetentionPolicy {
        max_age_ms: 100,
        confidential: false,
        max_evictions_per_cycle: 4,
    }
}

#[test]
fn derive_key_binds_every_declared_field() {
    let ns = namespace(1);
    let digests = [one_digest(1), one_digest(2)];
    let parameters: &[&[u8]] = &[b"quality=high", b"tile=32"];
    let base = key_for(&ns, &digests, parameters, fidelity());
    assert_eq!(
        base,
        key_for(&ns, &digests, parameters, fidelity()),
        "same inputs derive the same key"
    );

    let altered =
        |digests: &[[u8; 32]], parameters: &[&[u8]], fidelity: Fidelity, ns: &Namespace| {
            derive_key(ns, operation(), digests, parameters, fidelity).unwrap()
        };
    assert_ne!(
        base,
        altered(&digests, parameters, fidelity(), &namespace(2)),
        "namespace is bound"
    );
    assert_ne!(
        base,
        altered(
            &digests,
            parameters,
            Fidelity {
                max_error: 5,
                ..fidelity()
            },
            &ns
        ),
        "max_error is bound"
    );
    assert_ne!(
        base,
        altered(
            &digests,
            parameters,
            Fidelity {
                lossless: true,
                ..fidelity()
            },
            &ns
        ),
        "lossless is bound"
    );
    assert_ne!(
        base,
        altered(
            &digests,
            parameters,
            Fidelity {
                profile_tag: 12,
                ..fidelity()
            },
            &ns
        ),
        "profile_tag is bound"
    );
    assert_ne!(
        base,
        altered(&[one_digest(2), one_digest(1)], parameters, fidelity(), &ns),
        "input digest order is bound"
    );
    assert_ne!(
        base,
        altered(
            &[one_digest(1), one_digest(2), one_digest(3)],
            parameters,
            fidelity(),
            &ns
        ),
        "input digest set is bound"
    );
    assert_ne!(
        base,
        altered(&digests, &[b"quality=high", b"tile=33"], fidelity(), &ns),
        "parameter content is bound"
    );
    assert_ne!(
        base,
        altered(
            &digests,
            &[b"quality=high", b"tile=3", b"2"],
            fidelity(),
            &ns
        ),
        "parameters are length-delimited, not concatenated"
    );
    assert_ne!(
        base,
        derive_key(
            &ns,
            OperationId {
                name: "vvf.test.block-encode",
                version: 4
            },
            &digests,
            parameters,
            fidelity()
        )
        .unwrap(),
        "operation version is bound"
    );
    assert_ne!(
        base,
        derive_key(
            &ns,
            OperationId {
                name: "vvf.test.block-decode",
                version: 3
            },
            &digests,
            parameters,
            fidelity()
        )
        .unwrap(),
        "operation name is bound"
    );
}

#[test]
fn derive_key_rejects_unset_namespaces_and_oversized_parts() {
    let digests = [one_digest(1)];
    assert_eq!(
        derive_key(
            &Namespace([0u8; 16]),
            operation(),
            &digests,
            &[],
            fidelity()
        ),
        Err(Error::Invalid("DX cache namespace"))
    );
    assert_eq!(
        derive_key(
            &namespace(1),
            OperationId {
                name: "",
                version: 1
            },
            &digests,
            &[],
            fidelity()
        ),
        Err(Error::Limit("DX cache operation name"))
    );

    let many: Vec<[u8; 32]> = (0..257usize).map(|i| one_digest((i % 256) as u8)).collect();
    assert_eq!(
        derive_key(&namespace(1), operation(), &many, &[], fidelity()),
        Err(Error::Limit("DX cache key parts"))
    );

    let exactly: Vec<[u8; 32]> = (0..256usize).map(|i| one_digest((i % 256) as u8)).collect();
    assert!(
        derive_key(&namespace(1), operation(), &exactly, &[], fidelity()).is_ok(),
        "256 parts are accepted"
    );
    assert_eq!(
        derive_key(&namespace(1), operation(), &exactly, &[b"x"], fidelity()),
        Err(Error::Limit("DX cache key parts")),
        "parameters count toward the part bound"
    );
}

#[test]
fn insert_get_roundtrip_counts_hits_and_misses() {
    let mut cache = Cache::new(limits(), policy(), 0).unwrap();
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[b"p"], fidelity());
    assert_eq!(cache.stats(), CacheStats::default());
    cache.insert(key, ns, vec![7u8; 4], 0).unwrap();
    assert_eq!(
        cache.stats(),
        CacheStats {
            entries: 1,
            retained_bytes: 4,
            hits: 0,
            misses: 0
        }
    );
    assert_eq!(cache.get(&key, 1).unwrap().as_deref(), Some(&[7u8; 4][..]));
    assert_eq!(cache.stats().hits, 1);

    // The returned value is a clone; mutating it cannot corrupt the cache.
    let mut clone = cache.get(&key, 2).unwrap().unwrap();
    clone[0] = 0xFF;
    assert_eq!(cache.get(&key, 3).unwrap().as_deref(), Some(&[7u8; 4][..]));

    let missing = key_for(&ns, &[one_digest(9)], &[b"p"], fidelity());
    assert_eq!(cache.get(&missing, 4).unwrap(), None);
    assert_eq!(cache.stats().misses, 1);
}

#[test]
fn duplicate_insert_replaces_value_and_recounts_capacity() {
    let mut cache = Cache::new(limits(), policy(), 0).unwrap();
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[], fidelity());
    let mut first = Vec::with_capacity(16);
    first.push(1);
    let mut second = Vec::with_capacity(8);
    second.push(2);
    cache.insert(key, ns, first, 0).unwrap();
    assert_eq!(
        cache.stats().retained_bytes,
        16,
        "retained bytes count capacity, not length"
    );
    cache.insert(key, ns, second, 5).unwrap();
    assert_eq!(cache.stats().retained_bytes, 8, "bytes are recounted");
    assert_eq!(cache.stats().entries, 1, "replacement adds no entry");
    assert_eq!(cache.get(&key, 6).unwrap().as_deref(), Some(&[2u8][..]));
    assert_eq!(cache.stats().hits, 1);
    assert_eq!(cache.stats().misses, 0);
}

#[test]
fn lru_eviction_prefers_untouched_entries_and_lowest_key_ties() {
    let mut cache = Cache::new(
        CacheLimits {
            max_entries: 3,
            max_value_bytes: 16,
            max_total_bytes: 64,
        },
        policy(),
        0,
    )
    .unwrap();
    let ns = namespace(1);
    let k1 = key_for(&ns, &[one_digest(1)], &[], fidelity());
    let k2 = key_for(&ns, &[one_digest(2)], &[], fidelity());
    let k3 = key_for(&ns, &[one_digest(3)], &[], fidelity());
    let k4 = key_for(&ns, &[one_digest(4)], &[], fidelity());
    cache.insert(k1, ns, vec![1], 0).unwrap();
    cache.insert(k2, ns, vec![2], 0).unwrap();
    cache.insert(k3, ns, vec![3], 0).unwrap();
    cache.get(&k1, 5).unwrap();
    // Key order is digest byte order, not seed order; resolve ties against
    // the actual keys.
    let mut ties = [k2, k3];
    ties.sort();
    cache.insert(k4, ns, vec![4], 6).unwrap();
    assert_eq!(cache.stats().entries, 3);
    assert!(
        cache.get(&k1, 7).unwrap().is_some(),
        "recently used survives"
    );
    assert!(cache.get(&ties[1], 7).unwrap().is_some());
    assert!(cache.get(&k4, 7).unwrap().is_some());
    assert_eq!(
        cache.get(&ties[0], 7).unwrap(),
        None,
        "k2 or k3 (lowest key of equal recency) was evicted first"
    );
}

#[test]
fn eviction_ties_break_toward_the_lowest_key() {
    let mut cache = Cache::new(
        CacheLimits {
            max_entries: 2,
            max_value_bytes: 16,
            max_total_bytes: 64,
        },
        policy(),
        0,
    )
    .unwrap();
    let ns = namespace(1);
    let k1 = key_for(&ns, &[one_digest(1)], &[], fidelity());
    let k2 = key_for(&ns, &[one_digest(2)], &[], fidelity());
    let k3 = key_for(&ns, &[one_digest(3)], &[], fidelity());
    cache.insert(k1, ns, vec![1], 0).unwrap();
    cache.insert(k2, ns, vec![2], 0).unwrap();
    let mut ties = [k1, k2];
    ties.sort();
    cache.insert(k3, ns, vec![3], 0).unwrap();
    assert!(cache.get(&ties[1], 1).unwrap().is_some());
    assert!(cache.get(&k3, 1).unwrap().is_some());
    assert_eq!(
        cache.get(&ties[0], 1).unwrap(),
        None,
        "lowest key evicted on tie"
    );
}

#[test]
fn retain_expires_aged_entries_and_get_purges_on_reach() {
    let mut cache = Cache::new(limits(), policy(), 0).unwrap();
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[], fidelity());
    cache.insert(key, ns, vec![1], 0).unwrap();
    assert_eq!(
        cache.retain(50).unwrap(),
        RetentionReport {
            expired: 0,
            evicted: 0
        }
    );
    assert_eq!(
        cache.retain(100).unwrap(),
        RetentionReport {
            expired: 1,
            evicted: 0
        },
        "an entry that has reached max_age_ms expires"
    );
    assert_eq!(cache.stats().entries, 0);

    cache.insert(key, ns, vec![1], 200).unwrap();
    assert_eq!(
        cache.get(&key, 299).unwrap().as_deref(),
        Some(&[1u8][..]),
        "age just below max_age_ms still hits"
    );
    cache.insert(key, ns, vec![1], 300).unwrap();
    assert_eq!(
        cache.get(&key, 400).unwrap(),
        None,
        "entry reaching max_age_ms is purged on lookup"
    );
    assert_eq!(cache.stats().misses, 1);
    assert_eq!(cache.stats().entries, 0);
    assert_eq!(cache.get(&key, 401).unwrap(), None);
    assert_eq!(cache.stats().misses, 2, "purged entry stays a miss");
}

#[test]
fn insert_applies_expiry_before_making_room() {
    let tight = CacheLimits {
        max_entries: 2,
        max_value_bytes: 16,
        max_total_bytes: 64,
    };
    let mut cache = Cache::new(tight, policy(), 0).unwrap();
    let ns = namespace(1);
    let k1 = key_for(&ns, &[one_digest(1)], &[], fidelity());
    let k2 = key_for(&ns, &[one_digest(2)], &[], fidelity());
    let k3 = key_for(&ns, &[one_digest(3)], &[], fidelity());
    cache.insert(k1, ns, vec![1], 0).unwrap();
    cache.insert(k2, ns, vec![2], 0).unwrap();
    cache.insert(k3, ns, vec![3], 100).unwrap();
    assert_eq!(
        cache.stats().entries,
        1,
        "expired entries vacated space without evictions"
    );
    assert!(cache.get(&k3, 101).unwrap().is_some());
    assert_eq!(cache.get(&k1, 101).unwrap(), None);
    assert_eq!(cache.get(&k2, 101).unwrap(), None);
}

#[test]
fn exhausted_eviction_budget_returns_limit_until_retain() {
    let limits = CacheLimits {
        max_entries: 4,
        max_value_bytes: 8,
        max_total_bytes: 16,
    };
    let stingy = RetentionPolicy {
        max_age_ms: 10_000,
        confidential: false,
        max_evictions_per_cycle: 1,
    };
    let mut cache = Cache::new(limits, stingy, 0).unwrap();
    let ns = namespace(1);
    let keys: Vec<CacheKey> = (1..=4u8)
        .map(|i| key_for(&ns, &[one_digest(i)], &[], fidelity()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    for key in &keys {
        cache.insert(*key, ns, vec![0, 0, 0, 0], 0).unwrap();
    }
    assert_eq!(cache.stats().retained_bytes, 16);

    let mut big = Vec::with_capacity(8);
    big.push(9);
    let k5 = key_for(&ns, &[one_digest(5)], &[], fidelity());
    assert_eq!(
        cache.insert(k5, ns, big, 1),
        Err(Error::Limit("DX cache capacity")),
        "one eviction cannot satisfy both budgets"
    );
    // The bounded eviction work is kept: budget 1 removed the lowest key of
    // equal recency before the byte budget stopped the cycle.
    assert_eq!(cache.stats().entries, 3);
    assert_eq!(cache.stats().retained_bytes, 12);
    assert_eq!(cache.get(&sorted[0], 2).unwrap(), None);

    // Within limits now, so retain evicts nothing.
    assert_eq!(
        cache.retain(3).unwrap(),
        RetentionReport {
            expired: 0,
            evicted: 0
        }
    );

    // The retry still needs one budgeted eviction to fit the byte bound.
    let mut big = Vec::with_capacity(8);
    big.push(9);
    cache.insert(k5, ns, big, 4).unwrap();
    assert_eq!(cache.stats().entries, 3);
    assert_eq!(cache.stats().retained_bytes, 16);
    assert!(cache.get(&k5, 5).unwrap().is_some());
    assert_eq!(
        cache.get(&sorted[1], 5).unwrap(),
        None,
        "retry evicted the next LRU head (lowest key of equal recency)"
    );
    assert!(cache.get(&sorted[2], 5).unwrap().is_some());
    assert!(cache.get(&sorted[3], 5).unwrap().is_some());
}

#[test]
fn oversized_values_are_rejected_before_any_mutation() {
    let mut cache = Cache::new(limits(), policy(), 0).unwrap();
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[], fidelity());
    let mut oversized = Vec::with_capacity(17);
    oversized.push(1);
    assert_eq!(
        cache.insert(key, ns, oversized, 0),
        Err(Error::Limit("DX cache value bytes"))
    );
    assert_eq!(cache.stats().entries, 0);

    cache.insert(key, ns, vec![1], 0).unwrap();
    let mut oversized = Vec::with_capacity(17);
    oversized.push(1);
    assert!(
        cache.insert(key, ns, oversized, 1).is_err(),
        "even a duplicate replacement respects the per-value bound"
    );
    assert_eq!(
        cache.get(&key, 2).unwrap().as_deref(),
        Some(&[1u8][..]),
        "stored value survives the rejected replacement"
    );
}

#[test]
fn namespaces_isolate_storage_and_purges() {
    let mut cache = Cache::new(limits(), policy(), 0).unwrap();
    let a = namespace(1);
    let b = namespace(2);
    let ka = key_for(&a, &[one_digest(1)], &[], fidelity());
    let kb = key_for(&b, &[one_digest(1)], &[], fidelity());
    assert_ne!(ka, kb, "namespaces derive distinct keys");
    cache.insert(ka, a, vec![1], 0).unwrap();
    cache.insert(kb, b, vec![2], 0).unwrap();
    assert_eq!(cache.stats().entries, 2);
    assert_eq!(cache.purge_namespace(&a), 1);
    assert_eq!(cache.stats().entries, 1);
    assert_eq!(cache.stats().retained_bytes, 1);
    assert_eq!(
        cache.get(&ka, 1).unwrap(),
        None,
        "purged with its namespace"
    );
    assert!(
        cache.get(&kb, 2).unwrap().is_some(),
        "other namespace is untouched"
    );
    assert_eq!(cache.purge_namespace(&namespace(3)), 0);
}

#[test]
fn purge_removes_exactly_one_entry_and_confidential_wipe_keeps_books() {
    let confidential = RetentionPolicy {
        max_age_ms: 100,
        confidential: true,
        max_evictions_per_cycle: 4,
    };
    let mut cache = Cache::new(limits(), confidential, 0).unwrap();
    assert_eq!(cache.policy(), confidential);
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[], fidelity());
    cache.insert(key, ns, vec![3u8; 8], 0).unwrap();
    assert!(cache.purge(&key));
    assert_eq!(
        cache.stats(),
        CacheStats::default(),
        "zeroized buffer leaves nothing accounted"
    );
    assert!(!cache.purge(&key), "second purge finds nothing");
    assert_eq!(cache.get(&key, 1).unwrap(), None);
    assert_eq!(cache.stats().misses, 1);
}

#[test]
fn backwards_clock_samples_are_rejected_on_every_entry_point() {
    let mut cache = Cache::new(limits(), policy(), 10).unwrap();
    let ns = namespace(1);
    let key = key_for(&ns, &[one_digest(1)], &[], fidelity());
    assert_eq!(
        cache.get(&key, 9),
        Err(Error::Invalid("DX clock moved backwards"))
    );
    assert_eq!(
        cache.insert(key, ns, vec![1], 9),
        Err(Error::Invalid("DX clock moved backwards"))
    );
    assert_eq!(
        cache.retain(9),
        Err(Error::Invalid("DX clock moved backwards"))
    );
    assert!(
        cache.get(&key, 10).unwrap().is_none(),
        "equal sample is not backwards"
    );
    cache.insert(key, ns, vec![1], 11).unwrap();
    assert!(cache.get(&key, 12).unwrap().is_some());
}

#[test]
fn limits_and_policy_validation_rejects_zero_and_inverted_bounds() {
    let ok_policy = policy();
    let ok_limits = limits();
    for broken in [
        CacheLimits {
            max_entries: 4,
            max_value_bytes: 0,
            max_total_bytes: 64,
        },
        CacheLimits {
            max_entries: 4,
            max_value_bytes: 16,
            max_total_bytes: 0,
        },
        CacheLimits {
            max_entries: 4,
            max_value_bytes: 17,
            max_total_bytes: 16,
        },
    ] {
        assert!(matches!(
            Cache::new(broken, ok_policy, 0),
            Err(Error::Invalid("DX cache limits"))
        ));
    }
    assert!(matches!(
        Cache::new(
            ok_limits,
            RetentionPolicy {
                max_age_ms: 0,
                ..ok_policy
            },
            0
        ),
        Err(Error::Invalid("DX retention policy"))
    ));
    assert!(matches!(
        Cache::new(
            ok_limits,
            RetentionPolicy {
                max_evictions_per_cycle: 0,
                ..ok_policy
            },
            0
        ),
        Err(Error::Invalid("DX retention policy"))
    ));

    let mut cache = Cache::new(ok_limits, ok_policy, 0).unwrap();
    let key = key_for(&namespace(1), &[one_digest(1)], &[], fidelity());
    assert_eq!(
        cache.insert(key, Namespace([0u8; 16]), vec![1], 0),
        Err(Error::Invalid("DX cache namespace"))
    );
    assert_eq!(cache.stats().entries, 0);
}
