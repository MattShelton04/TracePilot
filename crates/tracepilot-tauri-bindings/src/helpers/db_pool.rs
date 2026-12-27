//! Bounded pool of warm read-only [`IndexDb`] connections.
//!
//! Opening a fresh SQLite connection on every IPC command re-parses
//! `sqlite_master`, re-runs PRAGMAs, and discards the 32 MiB page cache and
//! prepared-statement cache on every call. Reusing up to 4 idle read-only
//! connections per database path keeps page caches warm across back-to-back
//! IPC requests while WAL mode lets readers see newly committed writes
//! automatically.
//!
//! [`close_pooled_readers`] increments the pool generation and drops all idle
//! handles immediately so index file deletion/reset on Windows never hits
//! `ERROR_SHARING_VIOLATION`.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use tracepilot_indexer::index_db::IndexDb;

const MAX_POOLED_READERS: usize = 4;

struct PoolState {
    path: Option<PathBuf>,
    idle: Vec<IndexDb>,
}

static READER_POOL: LazyLock<Mutex<PoolState>> = LazyLock::new(|| {
    Mutex::new(PoolState {
        path: None,
        idle: Vec::new(),
    })
});

static POOL_GENERATION: AtomicU64 = AtomicU64::new(0);

/// A leased read-only [`IndexDb`] handle that returns to the pool on drop
/// unless the pool was closed/reset while the lease was active.
pub(crate) struct PooledIndexDb {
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
        if POOL_GENERATION.load(Ordering::Acquire) != self.generation {
            drop(db);
            return;
        }
        let Ok(mut state) = READER_POOL.lock() else {
            drop(db);
            return;
        };
        if POOL_GENERATION.load(Ordering::Acquire) != self.generation {
            drop(db);
            return;
        }
        match state.path.as_deref() {
            Some(p) if p == self.path.as_path() => {
                if state.idle.len() < MAX_POOLED_READERS {
                    state.idle.push(db);
                }
            }
            None => {
                state.path = Some(std::mem::take(&mut self.path));
                state.idle.push(db);
            }
            Some(_) => {
                // Path switched while this lease was checked out; drop old handle.
                drop(db);
            }
        }
    }
}

/// Borrow a warm read-only [`IndexDb`] for `path`, or open a new one when no
/// idle connection for `path` is available.
pub(crate) fn open_pooled_readonly(path: &Path) -> tracepilot_indexer::Result<PooledIndexDb> {
    let generation = POOL_GENERATION.load(Ordering::Acquire);
    let reused = READER_POOL.lock().ok().and_then(|mut state| {
        if state.path.as_deref() == Some(path) {
            state.idle.pop()
        } else {
            if state.path.is_some() {
                // Active DB path changed: release stale handles for the old path.
                state.idle.clear();
                state.path = Some(path.to_path_buf());
            }
            None
        }
    });

    let db = match reused {
        Some(db) => db,
        None => IndexDb::open_readonly(path)?,
    };

    Ok(PooledIndexDb {
        db: Some(db),
        path: path.to_path_buf(),
        generation,
    })
}

/// Immediately drop every idle pooled reader and prevent any currently checked
/// out handles from re-entering the pool when they finish. Must be called
/// before removing or replacing the index database files.
pub(crate) fn close_pooled_readers() {
    POOL_GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut state) = READER_POOL.lock() {
        state.idle.clear();
        state.path = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pooled_readers_reuse_connections_and_close_cleanly_before_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("index.db");
        let _writer = IndexDb::open_or_create(&db_path).unwrap();
        drop(_writer);

        close_pooled_readers();
        {
            let db1 = open_pooled_readonly(&db_path).unwrap();
            assert_eq!(db1.session_count().unwrap(), 0);
        }
        // Returned to pool for reuse.
        {
            let state = READER_POOL.lock().unwrap();
            assert_eq!(state.path.as_deref(), Some(db_path.as_path()));
            assert_eq!(state.idle.len(), 1);
        }
        {
            let db2 = open_pooled_readonly(&db_path).unwrap();
            assert_eq!(db2.session_count().unwrap(), 0);
        }

        // Closing readers drops idle handles and allows immediate removal.
        close_pooled_readers();
        assert!(READER_POOL.lock().unwrap().idle.is_empty());
        std::fs::remove_file(&db_path).unwrap();
    }
}
