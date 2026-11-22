//! Shared two-phase scoped handle/snapshot lease cache kernel for app-layer stores.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheQuotas {
    pub(crate) session_handles: Option<usize>,
    pub(crate) session_bytes: Option<usize>,
    pub(crate) global_handles: usize,
    pub(crate) global_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvictionPolicy {
    HardReject,
    ScopedLru,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheError {
    CapacityExceeded,
    Unavailable,
    ClockOverflow,
}

pub(crate) struct CacheEntry<Bucket, Value, Time> {
    pub(crate) bucket: Bucket,
    pub(crate) value: Value,
    pub(crate) expires_at: Time,
    pub(crate) access: u64,
    pub(crate) bytes: usize,
    pub(crate) prepared: bool,
}

pub(crate) struct PreparedItem<Value> {
    pub(crate) value: Value,
    pub(crate) bytes: usize,
}

pub(crate) struct ScopedLeaseCache<Bucket, Value, Time> {
    entries: BTreeMap<String, CacheEntry<Bucket, Value, Time>>,
    clock: u64,
    quotas: CacheQuotas,
    eviction: EvictionPolicy,
}

impl<Bucket, Value, Time> ScopedLeaseCache<Bucket, Value, Time>
where
    Bucket: Clone + PartialEq,
    Time: Copy + PartialOrd,
{
    pub(crate) fn new(quotas: CacheQuotas, eviction: EvictionPolicy) -> Self {
        Self {
            entries: BTreeMap::new(),
            clock: 0,
            quotas,
            eviction,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn total_bytes(&self) -> usize {
        self.entries.values().map(|e| e.bytes).sum()
    }

    pub(crate) fn clear(&mut self, mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>)) {
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            if let Some(entry) = self.entries.remove(&key) {
                on_remove(&key, entry);
            }
        }
    }

    fn tick(&mut self) -> Result<u64, CacheError> {
        self.clock = self.clock.checked_add(1).ok_or(CacheError::ClockOverflow)?;
        Ok(self.clock)
    }

    fn fresh_id(&self) -> String {
        loop {
            let id = uuid::Uuid::new_v4().to_string();
            if !self.entries.contains_key(&id) {
                return id;
            }
        }
    }

    pub(crate) fn purge(
        &mut self,
        now: Time,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) {
        let expired_ids: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, entry)| !(now < entry.expires_at))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired_ids {
            if let Some(entry) = self.entries.remove(&id) {
                on_remove(&id, entry);
            }
        }
    }

    fn make_room(
        &mut self,
        bucket: &Bucket,
        additional_handles: usize,
        additional_bytes: usize,
        protected: Option<&str>,
        on_remove: &mut impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<(), CacheError> {
        if self
            .quotas
            .session_handles
            .is_some_and(|limit| additional_handles > limit)
            || self
                .quotas
                .session_bytes
                .is_some_and(|limit| additional_bytes > limit)
            || additional_handles > self.quotas.global_handles
            || additional_bytes > self.quotas.global_bytes
        {
            return Err(CacheError::CapacityExceeded);
        }

        let mut session_handles_used = 0usize;
        let mut session_bytes_used = 0usize;
        let mut global_handles_used = self.entries.len();
        let mut global_bytes_used = 0usize;
        for entry in self.entries.values() {
            global_bytes_used += entry.bytes;
            if entry.bucket == *bucket {
                session_handles_used += 1;
                session_bytes_used += entry.bytes;
            }
        }

        // Plan evictions against the full request before removing any live entries.
        let mut selected = BTreeSet::new();
        let mut victims = Vec::new();
        loop {
            let session_full = self.quotas.session_handles.is_some_and(|limit| {
                session_handles_used
                    .checked_add(additional_handles)
                    .is_none_or(|total| total > limit)
            }) || self.quotas.session_bytes.is_some_and(|limit| {
                session_bytes_used
                    .checked_add(additional_bytes)
                    .is_none_or(|total| total > limit)
            });

            let global_full = global_handles_used
                .checked_add(additional_handles)
                .is_none_or(|total| total > self.quotas.global_handles)
                || global_bytes_used
                    .checked_add(additional_bytes)
                    .is_none_or(|total| total > self.quotas.global_bytes);

            if !session_full && !global_full {
                break;
            }

            if self.eviction == EvictionPolicy::HardReject {
                return Err(CacheError::CapacityExceeded);
            }
            let (id, entry) = self
                .entries
                .iter()
                .filter(|(id, entry)| {
                    !entry.prepared
                        && Some(id.as_str()) != protected
                        && (!session_full || entry.bucket == *bucket)
                        && !selected.contains(id.as_str())
                })
                .min_by_key(|(_, entry)| entry.access)
                .ok_or(CacheError::CapacityExceeded)?;
            selected.insert(id.as_str());
            victims.push(id.clone());
            global_handles_used -= 1;
            global_bytes_used -= entry.bytes;
            if entry.bucket == *bucket {
                session_handles_used -= 1;
                session_bytes_used -= entry.bytes;
            }
        }

        for id in victims {
            self.remove(&id, &mut *on_remove);
        }
        Ok(())
    }

    pub(crate) fn prepare_one_with(
        &mut self,
        bucket: &Bucket,
        bytes: usize,
        now: Time,
        expires_at: Time,
        build_value: impl FnOnce(&str) -> Value,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<String, CacheError> {
        self.purge(now, &mut on_remove);
        let access = self.clock.checked_add(1).ok_or(CacheError::ClockOverflow)?;
        self.make_room(bucket, 1, bytes, None, &mut on_remove)?;
        self.clock = access;
        let id = self.fresh_id();
        let value = build_value(&id);
        self.entries.insert(
            id.clone(),
            CacheEntry {
                bucket: bucket.clone(),
                value,
                expires_at,
                access,
                bytes,
                prepared: true,
            },
        );
        Ok(id)
    }

    pub(crate) fn prepare_batch(
        &mut self,
        bucket: &Bucket,
        items: Vec<PreparedItem<Value>>,
        now: Time,
        expires_at: Time,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<Vec<String>, CacheError> {
        self.purge(now, &mut on_remove);
        let mut total_bytes = 0usize;
        for item in &items {
            total_bytes = total_bytes
                .checked_add(item.bytes)
                .ok_or(CacheError::CapacityExceeded)?;
        }
        let ticks = u64::try_from(items.len()).map_err(|_| CacheError::ClockOverflow)?;
        let next_clock = self
            .clock
            .checked_add(ticks)
            .ok_or(CacheError::ClockOverflow)?;
        self.make_room(bucket, items.len(), total_bytes, None, &mut on_remove)?;

        let mut ids = Vec::with_capacity(items.len());
        for (item, previous_access) in items.into_iter().zip(self.clock..next_clock) {
            let id = self.fresh_id();
            self.entries.insert(
                id.clone(),
                CacheEntry {
                    bucket: bucket.clone(),
                    value: item.value,
                    expires_at,
                    access: previous_access + 1,
                    bytes: item.bytes,
                    prepared: true,
                },
            );
            ids.push(id);
        }
        self.clock = next_clock;
        Ok(ids)
    }

    pub(crate) fn commit(
        &mut self,
        ids: &[String],
        now: Time,
        mut predicate: impl FnMut(&CacheEntry<Bucket, Value, Time>) -> bool,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<(), CacheError> {
        self.purge(now, &mut on_remove);
        if ids.iter().any(|id| {
            !self
                .entries
                .get(id)
                .is_some_and(|entry| entry.prepared && predicate(entry))
        }) {
            return Err(CacheError::Unavailable);
        }
        for id in ids {
            if let Some(entry) = self.entries.get_mut(id) {
                entry.prepared = false;
            }
        }
        Ok(())
    }

    pub(crate) fn rollback(
        &mut self,
        ids: &[String],
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) {
        for id in ids {
            if let Some(entry) = self.entries.remove(id) {
                on_remove(id, entry);
            }
        }
    }

    pub(crate) fn resolve_mut(
        &mut self,
        id: &str,
        now: Time,
        allow_prepared: bool,
        mut predicate: impl FnMut(&CacheEntry<Bucket, Value, Time>) -> bool,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<&mut CacheEntry<Bucket, Value, Time>, CacheError> {
        self.purge(now, &mut on_remove);
        if !self
            .entries
            .get(id)
            .is_some_and(|entry| (allow_prepared || !entry.prepared) && predicate(entry))
        {
            return Err(CacheError::Unavailable);
        }
        let access = self.tick()?;
        let entry = self.entries.get_mut(id).ok_or(CacheError::Unavailable)?;
        entry.access = access;
        Ok(entry)
    }

    pub(crate) fn charge_additional_bytes(
        &mut self,
        id: &str,
        bucket: &Bucket,
        additional_bytes: usize,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) -> Result<&mut CacheEntry<Bucket, Value, Time>, CacheError> {
        self.make_room(bucket, 0, additional_bytes, Some(id), &mut on_remove)?;
        let entry = self.entries.get_mut(id).ok_or(CacheError::Unavailable)?;
        entry.bytes = entry
            .bytes
            .checked_add(additional_bytes)
            .ok_or(CacheError::CapacityExceeded)?;
        Ok(entry)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&CacheEntry<Bucket, Value, Time>> {
        self.entries.get(id)
    }

    pub(crate) fn remove(
        &mut self,
        id: &str,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) {
        if let Some(entry) = self.entries.remove(id) {
            on_remove(id, entry);
        }
    }

    pub(crate) fn retain(
        &mut self,
        mut keep: impl FnMut(&str, &CacheEntry<Bucket, Value, Time>) -> bool,
        mut on_remove: impl FnMut(&str, CacheEntry<Bucket, Value, Time>),
    ) {
        let remove_ids: Vec<String> = self
            .entries
            .iter()
            .filter(|(id, entry)| !keep(id.as_str(), entry))
            .map(|(id, _)| id.clone())
            .collect();
        for id in remove_ids {
            if let Some(entry) = self.entries.remove(&id) {
                on_remove(&id, entry);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> &BTreeMap<String, CacheEntry<Bucket, Value, Time>> {
        &self.entries
    }

    #[cfg(test)]
    pub(crate) fn entry_mut(&mut self, id: &str) -> Option<&mut CacheEntry<Bucket, Value, Time>> {
        self.entries.get_mut(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct TestLease {
        cache: Arc<Mutex<ScopedLeaseCache<String, String, u64>>>,
        ids: Vec<String>,
        active: bool,
    }

    impl Drop for TestLease {
        fn drop(&mut self) {
            if self.active {
                if let Ok(mut cache) = self.cache.lock() {
                    cache.rollback(&self.ids, |_, _| {});
                }
            }
        }
    }

    #[test]
    fn prepared_entries_are_invisible_to_public_resolve_and_protected_from_lru_eviction() {
        let mut cache = ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(2),
                session_bytes: Some(1024),
                global_handles: 4,
                global_bytes: 2048,
            },
            EvictionPolicy::ScopedLru,
        );
        let bucket = "session-a".to_string();
        let committed_ids = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "committed".to_string(),
                    bytes: 256,
                }],
                10,
                100,
                |_, _| {},
            )
            .expect("prepare committed");
        cache
            .commit(&committed_ids, 10, |e| e.bucket == bucket, |_, _| {})
            .expect("commit first");

        let pending_ids = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "pending".to_string(),
                    bytes: 256,
                }],
                11,
                101,
                |_, _| {},
            )
            .expect("prepare pending");

        // Uncommitted entry must be invisible to public resolve.
        assert_eq!(
            cache
                .resolve_mut(&pending_ids[0], 11, false, |e| e.bucket == bucket, |_, _| {})
                .err(),
            Some(CacheError::Unavailable)
        );
        // Prepared entry can be inspected when allow_prepared = true.
        assert_eq!(
            cache
                .resolve_mut(&pending_ids[0], 11, true, |e| e.bucket == bucket, |_, _| {})
                .expect("private view")
                .value,
            "pending"
        );

        // Next prepare exceeds session_handles=2; must evict committed entry, NOT pending entry.
        let mut evicted = Vec::new();
        let third_ids = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "third".to_string(),
                    bytes: 256,
                }],
                12,
                102,
                |id, _| evicted.push(id.to_string()),
            )
            .expect("evict committed entry for third");
        assert_eq!(evicted, committed_ids);
        assert!(cache.get(&pending_ids[0]).is_some());
        assert!(cache.get(&third_ids[0]).is_some());

        // Now both slots in session-a are uncommitted; a 4th prepare must fail instead of evicting prepared entries.
        let err = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "fourth".to_string(),
                    bytes: 256,
                }],
                13,
                103,
                |_, _| {},
            )
            .expect_err("cannot evict prepared entries");
        assert_eq!(err, CacheError::CapacityExceeded);
    }

    #[test]
    fn dropping_uncommitted_lease_releases_session_and_global_quota_immediately() {
        let cache = Arc::new(Mutex::new(ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(1),
                session_bytes: Some(512),
                global_handles: 1,
                global_bytes: 512,
            },
            EvictionPolicy::HardReject,
        )));
        let bucket = "session-a".to_string();
        let ids = cache
            .lock()
            .unwrap()
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "lease".to_string(),
                    bytes: 512,
                }],
                10,
                100,
                |_, _| {},
            )
            .expect("prepare lease");
        let lease = TestLease {
            cache: cache.clone(),
            ids,
            active: true,
        };
        assert_eq!(cache.lock().unwrap().len(), 1);
        assert_eq!(cache.lock().unwrap().total_bytes(), 512);
        assert_eq!(
            cache
                .lock()
                .unwrap()
                .prepare_batch(
                    &bucket,
                    vec![PreparedItem {
                        value: "blocked".to_string(),
                        bytes: 64,
                    }],
                    10,
                    100,
                    |_, _| {},
                )
                .err(),
            Some(CacheError::CapacityExceeded)
        );
        drop(lease);
        assert!(cache.lock().unwrap().is_empty());
        assert_eq!(cache.lock().unwrap().total_bytes(), 0);
        assert!(cache
            .lock()
            .unwrap()
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "after-drop".to_string(),
                    bytes: 512,
                }],
                10,
                100,
                |_, _| {},
            )
            .is_ok());
    }

    #[test]
    fn expired_entries_are_purged_before_quota_and_resolve_checks() {
        let mut cache = ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(1),
                session_bytes: Some(512),
                global_handles: 1,
                global_bytes: 512,
            },
            EvictionPolicy::HardReject,
        );
        let bucket = "session-a".to_string();
        let pending = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "expiring".to_string(),
                    bytes: 512,
                }],
                10,
                20,
                |_, _| {},
            )
            .expect("prepare expiring");
        // Commit at or after expires_at must purge and fail.
        assert_eq!(
            cache
                .commit(&pending, 20, |e| e.bucket == bucket, |_, _| {})
                .err(),
            Some(CacheError::Unavailable)
        );
        assert!(cache.is_empty());

        // Prepare and commit a fresh entry, then let it expire and verify quota frees automatically.
        let fresh = cache
            .prepare_batch(
                &bucket,
                vec![PreparedItem {
                    value: "live".to_string(),
                    bytes: 512,
                }],
                20,
                30,
                |_, _| {},
            )
            .expect("prepare fresh");
        cache
            .commit(&fresh, 25, |e| e.bucket == bucket, |_, _| {})
            .expect("commit fresh");
        assert_eq!(
            cache
                .resolve_mut(&fresh[0], 30, false, |e| e.bucket == bucket, |_, _| {})
                .err(),
            Some(CacheError::Unavailable)
        );
        assert!(cache.is_empty());
    }

    #[test]
    fn rejected_lru_batch_preserves_other_sessions_and_skips_eviction_callbacks() {
        let mut cache = ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(3),
                session_bytes: Some(1024),
                global_handles: 4,
                global_bytes: 1024,
            },
            EvictionPolicy::ScopedLru,
        );
        let item = || PreparedItem {
            value: (),
            bytes: 128,
        };
        let other = cache
            .prepare_batch(&"other", vec![item(), item()], 1, 100, |_, _| {})
            .unwrap();
        cache.commit(&other, 1, |_| true, |_, _| {}).unwrap();
        let pending = cache
            .prepare_batch(&"requesting", vec![item()], 1, 100, |_, _| {})
            .unwrap();
        let local = cache
            .prepare_batch(&"requesting", vec![item()], 1, 100, |_, _| {})
            .unwrap();
        cache.commit(&local, 1, |_| true, |_, _| {}).unwrap();
        let mut evicted = Vec::new();

        // Even evicting the local committed entry would leave one slot too few.
        assert_eq!(
            cache.prepare_batch(
                &"requesting",
                vec![item(), item(), item()],
                2,
                100,
                |id, _| evicted.push(id.to_owned()),
            ),
            Err(CacheError::CapacityExceeded)
        );
        assert!(evicted.is_empty());
        assert_eq!(cache.len(), 4);
        assert_eq!(cache.total_bytes(), 512);
        assert!(cache.get(&pending[0]).unwrap().prepared);
        for id in other.into_iter().chain(local) {
            assert!(!cache.get(&id).unwrap().prepared);
        }
    }

    #[test]
    fn eviction_policy_supports_both_hard_reject_and_scoped_lru_with_cascade_callback() {
        // HardReject refuses overflow and preserves existing entry.
        let mut hard = ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(1),
                session_bytes: None,
                global_handles: 2,
                global_bytes: 1024,
            },
            EvictionPolicy::HardReject,
        );
        let a = "session-a".to_string();
        let first = hard
            .prepare_batch(
                &a,
                vec![PreparedItem {
                    value: "first".to_string(),
                    bytes: 128,
                }],
                1,
                100,
                |_, _| {},
            )
            .expect("prepare first");
        hard.commit(&first, 1, |e| e.bucket == a, |_, _| {})
            .expect("commit first");
        assert_eq!(
            hard.prepare_batch(
                &a,
                vec![PreparedItem {
                    value: "second".to_string(),
                    bytes: 128,
                }],
                2,
                100,
                |_, _| {},
            )
            .err(),
            Some(CacheError::CapacityExceeded)
        );
        assert_eq!(
            hard.resolve_mut(&first[0], 2, false, |e| e.bucket == a, |_, _| {})
                .expect("still present")
                .value,
            "first"
        );

        // ScopedLru evicts least-recently-used committed entry and invokes cascade callback.
        let mut lru = ScopedLeaseCache::new(
            CacheQuotas {
                session_handles: Some(2),
                session_bytes: Some(1024),
                global_handles: 2,
                global_bytes: 1024,
            },
            EvictionPolicy::ScopedLru,
        );
        let first = lru
            .prepare_batch(
                &a,
                vec![PreparedItem {
                    value: "cursor-1".to_string(),
                    bytes: 256,
                }],
                1,
                100,
                |_, _| {},
            )
            .unwrap();
        lru.commit(&first, 1, |e| e.bucket == a, |_, _| {}).unwrap();
        let second = lru
            .prepare_batch(
                &a,
                vec![PreparedItem {
                    value: "cursor-2".to_string(),
                    bytes: 256,
                }],
                2,
                100,
                |_, _| {},
            )
            .unwrap();
        lru.commit(&second, 2, |e| e.bucket == a, |_, _| {}).unwrap();
        // Touch first so second becomes LRU victim.
        lru.resolve_mut(&first[0], 3, false, |e| e.bucket == a, |_, _| {})
            .unwrap();
        let mut cascaded = Vec::new();
        let third = lru
            .prepare_batch(
                &a,
                vec![PreparedItem {
                    value: "cursor-3".to_string(),
                    bytes: 256,
                }],
                4,
                100,
                |id, entry| cascaded.push((id.to_string(), entry.value)),
            )
            .unwrap();
        lru.commit(&third, 4, |e| e.bucket == a, |_, _| {}).unwrap();
        assert_eq!(cascaded, vec![(second[0].clone(), "cursor-2".to_string())]);
        assert!(lru.get(&first[0]).is_some());
        assert!(lru.get(&second[0]).is_none());
        assert!(lru.get(&third[0]).is_some());
    }
}
