//! Bounded pool of warm read-only [`IndexDb`] connections.
//!
//! Opening a fresh SQLite connection on every IPC command re-parses
//! `sqlite_master`, re-runs PRAGMAs, and discards the 32 MiB page cache and
//! prepared-statement cache on every call. Reusing up to 4 idle read-only
//! connections per database path keeps page caches warm across back-to-back
//! IPC requests while WAL mode lets readers see newly committed writes
//! automatically.
//!
//! Checkout and deletion use the same lock. Returning a reader never blocks:
//! a Windows deletion retry may be waiting for that very handle to close.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use tracepilot_indexer::index_db::IndexDb;

const MAX_POOLED_READERS: usize = 4;

#[derive(Default)]
struct PoolState {
    generation: u64,
    path: Option<PathBuf>,
    idle: Vec<IndexDb>,
}

static READER_POOL: LazyLock<Mutex<PoolState>> = LazyLock::new(Mutex::default);

/// A leased read-only [`IndexDb`] handle that returns to the pool on drop
/// unless the pool was closed/reset while the lease was active.
pub(crate) struct PooledIndexDb {
    pool: &'static Mutex<PoolState>,
    db: Option<IndexDb>,
    path: PathBuf,
    generation: u64,
}

impl Deref for PooledIndexDb {
    type Target = IndexDb;

    #[inline]
    fn deref(&self) -> &Self::Target {
        // `db` is always `Some` until `Drop` takes it.
        match self.db.as_ref() {
            Some(db) => db,
            None => unreachable!("PooledIndexDb dereferenced after drop"),
        }
    }
}

impl Drop for PooledIndexDb {
    fn drop(&mut self) {
        let Some(db) = self.db.take() else {
            return;
        };
        if let Ok(mut state) = self.pool.try_lock()
            && state.generation == self.generation
            && state.path.as_ref() == Some(&self.path)
            && state.idle.len() < MAX_POOLED_READERS
        {
            state.idle.push(db);
        }
    }
}

pub(crate) fn open_pooled_readonly(path: &Path) -> tracepilot_indexer::Result<PooledIndexDb> {
    checkout(&READER_POOL, path)
}

fn checkout(
    pool: &'static Mutex<PoolState>,
    path: &Path,
) -> tracepilot_indexer::Result<PooledIndexDb> {
    let mut state = pool.lock().unwrap_or_else(|e| e.into_inner());
    if state.path.as_deref() != Some(path) {
        state.idle.clear();
        state.path = Some(path.to_path_buf());
    }
    let db = match state.idle.pop() {
        Some(db) => db,
        None => IndexDb::open_readonly(path)?,
    };
    Ok(PooledIndexDb {
        pool,
        db: Some(db),
        path: path.to_path_buf(),
        generation: state.generation,
    })
}

/// Exclude new opens until the DB and both sidecars have been removed.
/// Leases from before reset must never return to the new pool.
pub(crate) fn with_readers_closed<T>(remove: impl FnOnce() -> T) -> T {
    reset(&READER_POOL, remove)
}

fn reset<T>(pool: &Mutex<PoolState>, remove: impl FnOnce() -> T) -> T {
    let mut state = pool.lock().unwrap_or_else(|e| e.into_inner());
    state.generation = state.generation.wrapping_add(1);
    state.idle.clear();
    remove()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_blocks_checkout_but_allows_active_readers_to_close() {
        static POOL: LazyLock<Mutex<PoolState>> = LazyLock::new(Mutex::default);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        drop(IndexDb::open_or_create(&path).unwrap());
        let active = checkout(&POOL, &path).unwrap();
        drop(checkout(&POOL, &path).unwrap());
        assert_eq!(POOL.lock().unwrap().idle.len(), 1);
        reset(&POOL, || {
            assert!(POOL.try_lock().is_err());
            drop(active);
            std::fs::remove_file(&path).unwrap();
        });
        assert!(POOL.lock().unwrap().idle.is_empty());
        assert!(checkout(&POOL, &path).is_err());
        drop(IndexDb::open_or_create(&path).unwrap());
        let delayed = checkout(&POOL, &path).unwrap();
        reset(&POOL, || {});
        drop(delayed);
        assert!(POOL.lock().unwrap().idle.is_empty());
    }
}
