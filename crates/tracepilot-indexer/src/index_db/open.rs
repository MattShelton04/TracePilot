//! Connection lifecycle for [`IndexDb`]: open/create, read-only open,
//! incremental auto_vacuum conversion, and transaction delimiters.

use super::IndexDb;
use super::migrations::run_migrations;
use crate::{Result, error::IndexerError};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::path::Path;

/// Page cache (negative = KiB) and in-memory temp storage for the writer.
const WRITER_PRAGMAS: &str = "PRAGMA cache_size=-65536; PRAGMA temp_store=MEMORY;";
/// Read-only tuning: 32 MiB page cache, in-memory temp B-trees, 256 MiB mmap.
const READONLY_PRAGMAS: &str = "PRAGMA busy_timeout=5000; PRAGMA cache_size=-32768; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456;";

impl IndexDb {
    /// Open or create the index database, running migrations as needed.
    pub fn open_or_create(path: &Path) -> Result<Self> {
        tracepilot_core::utils::fs::ensure_parent_dir(path)?;

        let mut conn =
            Connection::open(path).map_err(|e| IndexerError::database_open(path.display(), e))?;

        // Enable incremental auto_vacuum before creating the WAL/first page
        // for new databases; existing databases with auto_vacuum=NONE convert
        // via a one-time VACUUM.
        Self::ensure_incremental_auto_vacuum(&conn, path)?;

        // Performance and correctness pragmas (shared with orchestrator).
        tracepilot_core::utils::sqlite::configure_connection(&conn)
            .map_err(|e| IndexerError::database_config("Failed to set database pragmas", e))?;

        // Writer-only tuning. Search indexing inserts hundreds of thousands of
        // rows into a table with several secondary indexes plus FTS5; with
        // SQLite's default ~2 MiB page cache most index pages are evicted and
        // re-read between inserts. At most one writer connection is active
        // (indexing gates), so a larger cache is a bounded cost.
        conn.execute_batch(WRITER_PRAGMAS)
            .map_err(|e| IndexerError::database_config("Failed to set writer pragmas", e))?;

        run_migrations(&mut conn, Some(path))?;

        let mut db = Self { conn };

        tracepilot_core::attach_slow_query_profiler!(&mut db.conn, "index");

        Ok(db)
    }

    /// Open the index database in read-only mode (no WAL/SHM side-effects).
    ///
    /// Delegates to [`tracepilot_core::utils::sqlite::open_readonly`] for the
    /// read-only flag setup (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`),
    /// then applies the indexer-specific read-only PRAGMAs on top. The
    /// `TracePilotError` surfaced by the core helper flows into
    /// [`IndexerError::SessionParse`] via `From`.
    ///
    /// Use for all read operations (search, facets, analytics, listing).
    /// Skips migrations and won't create the DB if it doesn't exist.
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let conn = tracepilot_core::utils::sqlite::open_readonly(path)?;

        conn.execute_batch(READONLY_PRAGMAS)
            .map_err(|e| IndexerError::database_config("Failed to set readonly pragmas", e))?;

        Ok(Self { conn })
    }

    /// Run `f` inside a `BEGIN DEFERRED` transaction.
    ///
    /// - `f` returns `Ok`: the transaction is committed and the value returned.
    ///   If `COMMIT` fails, its error is returned and the transaction is rolled
    ///   back.
    /// - `f` returns `Err`: the transaction is rolled back and `f`'s error is
    ///   returned. A failed `ROLLBACK` is logged via `tracing::error!`.
    /// - `f` panics: the transaction is rolled back while unwinding and the
    ///   panic continues, so a caller that catches it gets the connection back
    ///   in autocommit mode.
    ///
    /// No rollback is attempted if SQLite has already ended the transaction,
    /// for example after `SQLITE_FULL` or `RAISE(ROLLBACK)`. The rollbacks after
    /// a failed `COMMIT` and during a panic are best effort: their own errors
    /// are discarded.
    ///
    /// The transaction must be the outermost one: if the connection is already
    /// inside a transaction, `BEGIN` fails, `f` doesn't run, and the outer
    /// transaction is left untouched.
    pub fn with_transaction<R>(&self, f: impl FnOnce(&IndexDb) -> Result<R>) -> Result<R> {
        self.transaction_with(TransactionBehavior::Deferred, f)
    }

    /// [`with_transaction`](Self::with_transaction), but `BEGIN IMMEDIATE`:
    /// the write lock is taken up front (waiting out `busy_timeout`), so a
    /// read inside `f` can't be invalidated by another writer's commit before
    /// `f` first writes (`SQLITE_BUSY_SNAPSHOT`). Use it for short writes made
    /// outside the indexer.
    pub fn with_immediate_transaction<R>(
        &self,
        f: impl FnOnce(&IndexDb) -> Result<R>,
    ) -> Result<R> {
        self.transaction_with(TransactionBehavior::Immediate, f)
    }

    fn transaction_with<R>(
        &self,
        behavior: TransactionBehavior,
        f: impl FnOnce(&IndexDb) -> Result<R>,
    ) -> Result<R> {
        // This is `unchecked_transaction()` with the behavior pinned. Dropping
        // the guard (a failed commit or a panic in `f`) rolls back.
        let transaction = Transaction::new_unchecked(&self.conn, behavior)?;
        match f(self) {
            Ok(value) => {
                transaction.commit()?;
                Ok(value)
            }
            Err(err) => {
                // `finish` rolls back (the guard's drop behavior) unless SQLite
                // already ended the transaction, which isn't a rollback failure.
                if let Err(rb) = transaction.finish() {
                    tracing::error!(
                        error = %rb,
                        "Failed to roll back transaction after closure error"
                    );
                }
                Err(err)
            }
        }
    }

    /// Ensure new databases start with incremental auto_vacuum, and existing
    /// databases with `auto_vacuum=NONE` convert via a one-time VACUUM.
    fn ensure_incremental_auto_vacuum(conn: &Connection, path: &Path) -> Result<()> {
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap_or(0);
        if pages == 0 {
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")
                .map_err(|e| IndexerError::database_config("Failed to set auto_vacuum", e))?;
            return Ok(());
        }

        let current: i64 = conn
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
            .unwrap_or(0);
        if current == 2 {
            return Ok(());
        }

        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL")
            .map_err(|e| IndexerError::database_config("Failed to set auto_vacuum", e))?;

        // Existing non-empty DB needs VACUUM to persist the mode change.
        // Failure is non-fatal — retries on next open.
        tracing::info!(
            "Converting to incremental auto_vacuum (one-time VACUUM): {}",
            path.display()
        );
        if let Err(e) = conn.execute_batch("VACUUM") {
            tracing::warn!(error = %e, "One-time VACUUM failed (will retry on next open)");
        }
        Ok(())
    }
}
