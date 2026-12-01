//! Content-addressed cache for distributed assets and results with namespace
//! isolation and retention enforcement.
//!
//! Boundaries: the cache is strictly in-memory and nothing survives a restart;
//! there is no cross-process locking, no transport and no trust — this is not
//! a remote cache server, and durable sharing between processes must come
//! from the journal/checkpoint layers. Keys are domain-separated SHA-256
//! digests over namespace, operation identity, ordered input digests,
//! length-delimited parameters and fidelity tags, so equal keys imply equal
//! recorded inputs; a lookup verifies nothing beyond the key itself.
//! Confidential zeroization is best-effort over owned buffers and says
//! nothing about swap, CPU caches, allocator reuse, or clones the caller
//! already received. All timestamps are milliseconds on one coordinator's
//! monotonic clock (same discipline as leases); they are never compared with
//! wall time and never persisted. Byte accounting counts `Vec::capacity`,
//! including spare allocation, like `ResultStore` — not process RSS.
use crate::digest::domain_separated;
use std::collections::BTreeMap;
use vvf_core::Error;

pub use crate::retention::{RetentionPolicy, RetentionReport};

/// Namespace isolation: entries are stored and looked up inside one namespace;
/// no lookup, eviction or purge ever crosses namespaces. All-zero namespaces
/// are rejected to catch unset fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Namespace(pub [u8; 16]);

/// Static operation names bound profile growth (compare `ReadyJob` labels).
#[derive(Clone, Copy, Debug)]
pub struct OperationId {
    pub name: &'static str,
    pub version: u32,
}

/// Declared fidelity and deterministic-profile tags folded into the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fidelity {
    pub max_error: u32,
    pub lossless: bool,
    pub profile_tag: u32,
}

/// Domain-separated content-addressed key over namespace, operation
/// name/version, ordered input digests, length-delimited parameters and the
/// fidelity fields. Keys are unique in the cache map; derive them with the
/// namespace they will be stored under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CacheKey(pub [u8; 32]);

/// Domain for cache-key digests; distinct from every other DX record kind.
const KEY_DOMAIN: &[u8] = b"vvf-dx-cache-key-v1";

/// Upper bound on caller-supplied key parts (input digests plus parameters),
/// keeping key derivation allocation and work bounded and static.
const MAX_KEY_PARTS: usize = 256;

/// Domain-separated content-addressed key over namespace, operation
/// name/version, ordered input digests, length-delimited parameters and the
/// fidelity fields. Input order is significant: permuting digests changes the
/// key. Parameters are length-delimited by the digest itself, so
/// concatenations that differ only in boundaries cannot collide. Errors with
/// `Limit` when the part count exceeds 256 or an operation name is empty, and
/// with `Invalid` for an all-zero namespace.
pub fn derive_key(
    namespace: &Namespace,
    operation: OperationId,
    input_digests: &[[u8; 32]],
    parameters: &[&[u8]],
    fidelity: Fidelity,
) -> Result<CacheKey, Error> {
    if namespace.0 == [0u8; 16] {
        return Err(Error::Invalid("DX cache namespace"));
    }
    if operation.name.is_empty() {
        return Err(Error::Limit("DX cache operation name"));
    }
    let caller_parts = input_digests
        .len()
        .checked_add(parameters.len())
        .ok_or(Error::Limit("DX cache key parts"))?;
    if caller_parts > MAX_KEY_PARTS {
        return Err(Error::Limit("DX cache key parts"));
    }
    let version = operation.version.to_be_bytes();
    let max_error = fidelity.max_error.to_be_bytes();
    let lossless = [u8::from(fidelity.lossless)];
    let profile_tag = fidelity.profile_tag.to_be_bytes();
    let mut parts: Vec<&[u8]> = Vec::with_capacity(caller_parts + 5);
    parts.push(&namespace.0[..]);
    parts.push(operation.name.as_bytes());
    parts.push(&version[..]);
    parts.extend(input_digests.iter().map(|digest| &digest[..]));
    parts.extend_from_slice(parameters);
    parts.push(&max_error[..]);
    parts.push(&lossless[..]);
    parts.push(&profile_tag[..]);
    Ok(CacheKey(domain_separated(KEY_DOMAIN, &parts)))
}

/// Hard bounds for one cache instance. They bound retained bytes and entry
/// count, not process RSS or metadata/allocator overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    pub max_entries: usize,
    /// Nonzero and at most `max_total_bytes`.
    pub max_value_bytes: usize,
    /// Nonzero; accounted with `Vec::capacity`, like `ResultStore`.
    pub max_total_bytes: usize,
}

/// Lifetime hit/miss counters; both saturate rather than overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub entries: usize,
    pub retained_bytes: usize,
    pub hits: u64,
    pub misses: u64,
}

struct Entry {
    namespace: Namespace,
    value: Vec<u8>,
    inserted_ms: u64,
    last_used_ms: u64,
}

/// Bounded in-memory, content-addressed cache for distributed assets and
/// verified operation results, with namespace isolation, age expiry, LRU
/// eviction budgets and confidential-media purge semantics. Nothing here is
/// durable, shared or remote: eviction and expiry only free coordinator
/// memory.
pub struct Cache {
    limits: CacheLimits,
    policy: RetentionPolicy,
    now_ms: u64,
    entries: BTreeMap<CacheKey, Entry>,
    retained: usize,
    hits: u64,
    misses: u64,
}

/// Overwrites every allocated byte, including spare capacity, before the
/// buffer drops. Best-effort only; see the module boundary notes.
fn wipe(mut value: Vec<u8>, confidential: bool) {
    if confidential {
        let capacity = value.capacity();
        value.resize(capacity, 0);
    }
}

impl Cache {
    /// Validates limits and policy. `now_ms` starts a monotonic coordinator
    /// clock (same discipline as leases: never compared to wall time).
    pub fn new(limits: CacheLimits, policy: RetentionPolicy, now_ms: u64) -> Result<Self, Error> {
        policy.validate()?;
        if limits.max_total_bytes == 0
            || limits.max_value_bytes == 0
            || limits.max_value_bytes > limits.max_total_bytes
        {
            return Err(Error::Invalid("DX cache limits"));
        }
        Ok(Self {
            limits,
            policy,
            now_ms,
            entries: BTreeMap::new(),
            retained: 0,
            hits: 0,
            misses: 0,
        })
    }

    fn advance(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.now_ms {
            return Err(Error::Invalid("DX clock moved backwards"));
        }
        self.now_ms = now_ms;
        Ok(())
    }

    /// Whether storing `needed` capacity bytes for `key` would exceed the
    /// entry or byte budget, treating an already stored copy of the key as
    /// replaceable in place.
    fn exceeds_budget(&self, key: &CacheKey, duplicate: bool, needed: usize) -> bool {
        let duplicate_capacity = if duplicate {
            self.entries
                .get(key)
                .map_or(0, |entry| entry.value.capacity())
        } else {
            0
        };
        let bytes = self
            .retained
            .saturating_sub(duplicate_capacity)
            .saturating_add(needed);
        let entries = self.entries.len() + usize::from(!duplicate);
        bytes > self.limits.max_total_bytes || entries > self.limits.max_entries
    }

    /// Entry keys ordered by least-recent use, then lowest key, so eviction
    /// is deterministic. Bounded by the validated `max_entries`.
    fn lru_candidates(&self) -> Vec<CacheKey> {
        let mut order: Vec<(u64, CacheKey)> = self
            .entries
            .iter()
            .map(|(&key, entry)| (entry.last_used_ms, key))
            .collect();
        order.sort_unstable();
        order.into_iter().map(|(_, key)| key).collect()
    }

    /// Purges every entry that has reached `max_age_ms`; returns how many.
    fn expire(&mut self, now_ms: u64) -> usize {
        let expired: Vec<CacheKey> = self
            .entries
            .iter()
            .filter(|(_, entry)| now_ms.saturating_sub(entry.inserted_ms) >= self.policy.max_age_ms)
            .map(|(&key, _)| key)
            .collect();
        for key in &expired {
            if let Some(entry) = self.entries.remove(key) {
                self.retained -= entry.value.capacity();
                wipe(entry.value, self.policy.confidential);
            }
        }
        expired.len()
    }

    /// Returns a clone of the cached value for an exact key inside the entry's
    /// own namespace. Advances the clock (backwards time is `Invalid`), purges
    /// an entry that has reached `max_age_ms`, counts hit/miss, and touches
    /// LRU recency on a hit. The clone reserves the stored capacity up front
    /// so an allocation-bound rejection leaves state unchanged.
    pub fn get(&mut self, key: &CacheKey, now_ms: u64) -> Result<Option<Vec<u8>>, Error> {
        self.advance(now_ms)?;
        let (capacity, expired) = match self.entries.get(key) {
            Some(entry) => (
                entry.value.capacity(),
                now_ms.saturating_sub(entry.inserted_ms) >= self.policy.max_age_ms,
            ),
            None => {
                self.misses = self.misses.saturating_add(1);
                return Ok(None);
            }
        };
        if expired {
            if let Some(entry) = self.entries.remove(key) {
                self.retained -= entry.value.capacity();
                wipe(entry.value, self.policy.confidential);
            }
            self.misses = self.misses.saturating_add(1);
            return Ok(None);
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(capacity)
            .map_err(|_| Error::Limit("DX cache copy bytes"))?;
        copy.extend_from_slice(
            &self
                .entries
                .get(key)
                .ok_or(Error::Invalid("DX cache entry vanished"))?
                .value,
        );
        let entry = self
            .entries
            .get_mut(key)
            .ok_or(Error::Invalid("DX cache entry vanished"))?;
        entry.last_used_ms = now_ms;
        self.hits = self.hits.saturating_add(1);
        Ok(Some(copy))
    }

    /// Capacity-accounted insert. The value is rejected with `Limit` when
    /// larger than `max_value_bytes`. First applies expiry, then evicts
    /// least-recently used entries (oldest `last_used`, then lowest key,
    /// deterministic) up to `max_evictions_per_cycle` entries to make room; if
    /// it still cannot fit the capacity-accounted value, returns `Limit`
    /// (retryable after `retain`). A duplicate key replaces the stored value
    /// (recount bytes, refresh inserted time) without counting as an eviction.
    pub fn insert(
        &mut self,
        key: CacheKey,
        namespace: Namespace,
        value: Vec<u8>,
        now_ms: u64,
    ) -> Result<(), Error> {
        self.advance(now_ms)?;
        if namespace.0 == [0u8; 16] {
            return Err(Error::Invalid("DX cache namespace"));
        }
        if value.capacity() > self.limits.max_value_bytes {
            return Err(Error::Limit("DX cache value bytes"));
        }
        self.expire(now_ms);
        let needed = value.capacity();
        let mut duplicate = self.entries.contains_key(&key);
        if self.exceeds_budget(&key, duplicate, needed) {
            let mut evictions = 0;
            for victim in self.lru_candidates() {
                if evictions >= self.policy.max_evictions_per_cycle
                    || !self.exceeds_budget(&key, duplicate, needed)
                {
                    break;
                }
                // If the stored copy of this key is itself the chosen victim,
                // evicting it counts as an eviction; the replacement below
                // never does.
                if victim == key {
                    duplicate = false;
                }
                if let Some(entry) = self.entries.remove(&victim) {
                    self.retained -= entry.value.capacity();
                    wipe(entry.value, self.policy.confidential);
                    evictions += 1;
                }
            }
            if self.exceeds_budget(&key, duplicate, needed) {
                return Err(Error::Limit("DX cache capacity"));
            }
        }
        if let Some(old) = self.entries.remove(&key) {
            self.retained -= old.value.capacity();
            wipe(old.value, self.policy.confidential);
        }
        self.retained += needed;
        self.entries.insert(
            key,
            Entry {
                namespace,
                value,
                inserted_ms: now_ms,
                last_used_ms: now_ms,
            },
        );
        Ok(())
    }

    /// Removes one entry; `true` when it existed. Confidential values are
    /// zeroized before the buffer drops.
    pub fn purge(&mut self, key: &CacheKey) -> bool {
        match self.entries.remove(key) {
            Some(entry) => {
                self.retained -= entry.value.capacity();
                wipe(entry.value, self.policy.confidential);
                true
            }
            None => false,
        }
    }

    /// Removes every entry of one namespace (confidential-media wipe); returns
    /// how many entries were removed. No other namespace is touched.
    pub fn purge_namespace(&mut self, namespace: &Namespace) -> usize {
        let doomed: Vec<CacheKey> = self
            .entries
            .iter()
            .filter(|(_, entry)| &entry.namespace == namespace)
            .map(|(&key, _)| key)
            .collect();
        for key in &doomed {
            if let Some(entry) = self.entries.remove(key) {
                self.retained -= entry.value.capacity();
                wipe(entry.value, self.policy.confidential);
            }
        }
        doomed.len()
    }

    /// Applies the retention policy: expiry by age, then LRU eviction until
    /// within `max_total_bytes`/`max_entries`, bounded by
    /// `max_evictions_per_cycle` per call. Backwards time is `Invalid`.
    pub fn retain(&mut self, now_ms: u64) -> Result<RetentionReport, Error> {
        self.advance(now_ms)?;
        let expired = self.expire(now_ms);
        let mut evicted = 0;
        if self.entries.len() > self.limits.max_entries
            || self.retained > self.limits.max_total_bytes
        {
            for victim in self.lru_candidates() {
                if evicted >= self.policy.max_evictions_per_cycle
                    || (self.entries.len() <= self.limits.max_entries
                        && self.retained <= self.limits.max_total_bytes)
                {
                    break;
                }
                if let Some(entry) = self.entries.remove(&victim) {
                    self.retained -= entry.value.capacity();
                    wipe(entry.value, self.policy.confidential);
                    evicted += 1;
                }
            }
        }
        Ok(RetentionReport { expired, evicted })
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.entries.len(),
            retained_bytes: self.retained,
            hits: self.hits,
            misses: self.misses,
        }
    }

    pub fn policy(&self) -> RetentionPolicy {
        self.policy
    }
}
