//! Full and incremental reindex of session metadata and analytics, across
//! every source of an [`IndexScope`].

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use tracepilot_core::provider::{SessionLocator, SessionProvider, SessionSource};

use crate::Result;
use crate::error::{IndexerError, source_label};
use crate::index_db;
use crate::index_db::session_writer::prepare_snapshot;
use crate::indexing::PassCoverage;
use crate::indexing::handoff::{HandoffCollector, SearchHandoff};
use crate::indexing::inventory::{self, SourcePass};
use crate::indexing::pipeline::{self, Flow, Outcome};
use crate::indexing::progress::{IndexingProgress, ProgressTracker};
use crate::indexing::scope::{IndexScope, stale_source};

/// Perform a full reindex of all sessions, pruning any that no longer exist on disk.
pub fn reindex_all(session_state_dir: &Path, index_db_path: &Path) -> Result<usize> {
    reindex_all_with_progress(session_state_dir, index_db_path, |_, _| {})
}

/// Full reindex with a simple progress callback invoked as `on_progress(current, total)`.
pub fn reindex_all_with_progress(
    session_state_dir: &Path,
    index_db_path: &Path,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<usize> {
    reindex_all_with_rich_progress(session_state_dir, index_db_path, |p| {
        on_progress(p.current, p.total);
    })
}

/// Full reindex of the Copilot sessions under `session_state_dir`.
pub fn reindex_all_with_rich_progress(
    session_state_dir: &Path,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<usize> {
    reindex_all_scoped(
        &IndexScope::copilot(session_state_dir),
        index_db_path,
        on_progress,
    )
}

/// Full reindex of every source in `scope`, with enriched progress.
///
/// Uses Rayon to parse sessions in parallel (CPU/IO-bound), then writes
/// results to SQLite sequentially (rusqlite::Connection is !Send).
#[tracing::instrument(skip_all)]
pub fn reindex_all_scoped(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<usize> {
    reindex_sources(scope, index_db_path, false, None, on_progress).map(|pass| pass.indexed)
}

/// Fail if discarding the index at `index_db_path` would lose sessions that
/// a rebuild can't restore. Check this before deleting an index: a rebuild
/// restores only what it can read, so a source that can't list its whole
/// root must have nothing indexed. When the index can't be read, every such
/// source counts as having indexed sessions.
pub fn ensure_complete_inventory(scope: &IndexScope, index_db_path: &Path) -> Result<()> {
    for provider in scope.registry().providers() {
        let complete = provider.root_exists()
            && provider.discover(&|| false).is_ok()
            && provider.root_exists();
        let source = provider.source();
        if !complete && has_indexed_sessions(index_db_path, source) {
            return Err(IndexerError::IncompleteInventory {
                name: source_label(source).to_string(),
            });
        }
    }
    Ok(())
}

/// Whether the index may hold sessions of `source`: true unless the index is
/// missing or can be read and has none.
fn has_indexed_sessions(index_db_path: &Path, source: SessionSource) -> bool {
    match index_db_path.try_exists() {
        Ok(false) => return false,
        Ok(true) => {}
        Err(error) => {
            tracing::warn!(error = %error, "Index not checked before rebuild");
            return true;
        }
    }
    let indexed = index_db::IndexDb::open_readonly(index_db_path).and_then(|db| {
        Ok(db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE source = ?1)",
            [source.as_str()],
            |row| row.get::<_, bool>(0),
        )?)
    });
    indexed.unwrap_or_else(|error| {
        tracing::warn!(source = source.as_str(), error = %error, "Index not checked before rebuild");
        true
    })
}

/// Reindex only sessions whose workspace.yaml/events.jsonl changed or analytics version bumped.
pub fn reindex_incremental(
    session_state_dir: &Path,
    index_db_path: &Path,
) -> Result<(usize, usize)> {
    reindex_incremental_with_progress(session_state_dir, index_db_path, |_, _| {})
}

/// Incremental reindex with a simple progress callback invoked as `on_progress(current, total)`.
pub fn reindex_incremental_with_progress(
    session_state_dir: &Path,
    index_db_path: &Path,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<(usize, usize)> {
    reindex_incremental_with_rich_progress(session_state_dir, index_db_path, |p| {
        on_progress(p.current, p.total);
    })
}

/// Incremental reindex of the Copilot sessions under `session_state_dir`.
pub fn reindex_incremental_with_rich_progress(
    session_state_dir: &Path,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<(usize, usize)> {
    reindex_incremental_scoped(
        &IndexScope::copilot(session_state_dir),
        index_db_path,
        on_progress,
    )
}

/// Incremental reindex of every source in `scope`: only sessions whose
/// source fingerprint changed, or whose analytics version is old.
///
/// Emits progress for every session (including skipped ones) so the loading
/// screen tracks smoothly. Stale sessions are parsed in parallel via Rayon,
/// then written sequentially.
#[tracing::instrument(skip_all)]
pub fn reindex_incremental_scoped(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<(usize, usize)> {
    reindex_incremental_covered(scope, index_db_path, on_progress)
        .map(|pass| (pass.indexed, pass.skipped))
}

/// [`reindex_incremental_scoped`], also reporting whether the pass covered
/// every source and session: a session it found stale but could not write
/// leaves it incomplete.
pub fn reindex_incremental_covered(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<PassCoverage> {
    reindex_sources(scope, index_db_path, true, None, on_progress)
}

/// [`reindex_incremental_covered`], also extracting the search content of the
/// sessions it indexes from the events it parses for them.
///
/// The handoff is `None` when the pass is incomplete, or when its sessions'
/// rows didn't fit a bounded amount of memory. Writing it with
/// [`write_search_handoff`](crate::write_search_handoff) brings search up to
/// date only if every session's search content was fresh before this pass;
/// otherwise run the search pass.
pub fn reindex_incremental_with_search(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&IndexingProgress),
) -> Result<(PassCoverage, Option<SearchHandoff>)> {
    let collector = HandoffCollector::new();
    let pass = reindex_sources(scope, index_db_path, true, Some(&collector), on_progress)?;
    let handoff = collector.finish().filter(|_| pass.complete);
    Ok((pass, handoff))
}

fn reindex_sources(
    scope: &IndexScope,
    index_db_path: &Path,
    incremental: bool,
    handoff: Option<&HandoffCollector>,
    mut on_progress: impl FnMut(&IndexingProgress),
) -> Result<PassCoverage> {
    let start = std::time::Instant::now();
    let passes = inventory::discover(scope, &|| false)?;
    let db = index_db::IndexDb::open_or_create(index_db_path)?;

    let total = passes.iter().map(|pass| pass.sessions.len()).sum();
    let mut tracker = ProgressTracker::new(total);
    if !incremental {
        // Emit initial progress so UI loading screen initializes immediately.
        // For zero sessions this is also the final emission.
        tracker.emit(&mut on_progress, None);
    }

    let stored_map = if incremental {
        Some(db.load_session_staleness_map()?)
    } else {
        None
    };
    let (mut indexed, mut skipped, mut pruned) = (0, 0, 0);
    for pass in &passes {
        let source = pass.provider.source();
        tracker.begin_source(source, pass.sessions.len());
        let stale: Vec<&SessionLocator> = match &stored_map {
            None => pass.sessions.iter().collect(),
            Some(stored_map) => {
                let request_sessions = if source == SessionSource::ClaudeCode {
                    db.load_request_record_sessions()?
                } else {
                    HashSet::new()
                };
                let min_version = index_db::IndexDb::session_analytics_version(source);
                let provider = pass.provider.as_ref();
                let check_one = |session: &SessionLocator| -> bool {
                    let Some((Some(stored_fp), version)) = stored_map.get(session.id.as_str())
                    else {
                        return true;
                    };
                    if *version < min_version {
                        return true;
                    }
                    if source == SessionSource::ClaudeCode
                        && request_sessions.contains(session.id.as_str())
                    {
                        return true;
                    }
                    provider
                        .fingerprint(session)
                        .and_then(|fp| provider.stored_fingerprint(&fp))
                        .map_or(true, |current| stored_fp != &current)
                };
                let flags: Vec<bool> = if pass.sessions.len() >= 16 {
                    use rayon::prelude::*;
                    pass.sessions.par_iter().map(check_one).collect()
                } else {
                    pass.sessions.iter().map(check_one).collect()
                };
                let mut out = Vec::new();
                for (session, is_stale) in pass.sessions.iter().zip(flags) {
                    if is_stale {
                        out.push(session);
                    } else {
                        skipped += 1;
                        tracker.increment();
                        tracker.emit_if_ready(&mut on_progress, None);
                    }
                }
                out
            }
        };
        match index_batches(
            &db,
            scope,
            &pass.provider,
            &stale,
            handoff,
            &mut tracker,
            &mut on_progress,
        ) {
            Ok(count) => indexed += count,
            Err(IndexerError::StaleSource { .. }) => {
                tracing::info!(
                    source = source.as_str(),
                    "Source configuration changed; its sessions were not indexed"
                );
                tracker.finish_source();
                tracker.emit_if_ready(&mut on_progress, None);
                continue;
            }
            Err(error) => return Err(error),
        }
        pruned += prune(&db, scope, pass);
    }
    // Final 100% emission is guaranteed by is_complete() in emit_if_ready.

    tracing::debug!(
        indexed,
        skipped,
        pruned,
        total,
        incremental,
        elapsed_ms = start.elapsed().as_millis(),
        "Reindex complete"
    );
    Ok(PassCoverage::new(
        scope,
        passes.len(),
        total,
        indexed,
        skipped,
        pruned,
    ))
}

/// Remove a source's sessions that no longer exist, but only after a
/// complete inventory of its root. Returns the number of pruned rows.
fn prune(db: &index_db::IndexDb, scope: &IndexScope, pass: &SourcePass) -> usize {
    let source = pass.provider.source();
    if !pass.complete {
        return 0;
    }
    let live_ids: HashSet<&str> = pass.sessions.iter().map(|s| s.id.as_str()).collect();
    match db.prune_source(source, &live_ids, &|| scope.is_current(source)) {
        Ok(0) => 0,
        Ok(pruned) => {
            tracing::info!(
                source = source.as_str(),
                pruned,
                "Pruned deleted sessions from index"
            );
            pruned
        }
        Err(IndexerError::StaleSource { .. }) => {
            tracing::info!(
                source = source.as_str(),
                "Source configuration changed; prune rolled back"
            );
            0
        }
        Err(e) => {
            tracing::warn!(source = source.as_str(), error = %e, "Failed to prune deleted sessions");
            0
        }
    }
}

/// Batches are written as they are prepared, one transaction each, while others
/// are prepared (see [`pipeline`]), so memory is independent of the total
/// number of sessions. SQLite transactions are bounded by the same batch.
///
/// A session whose write fails keeps its previous rows while the rest of its
/// batch commits, unless the failure ended the whole transaction: then none
/// of the batch is committed and the pass fails with that error.
///
/// Fails with [`IndexerError::StaleSource`], after rolling back the current
/// batch, when the source's configuration changes. Progress totals drop the
/// sessions of a batch that was rolled back.
fn index_batches(
    db: &index_db::IndexDb,
    scope: &IndexScope,
    provider: &Arc<dyn SessionProvider>,
    sessions: &[&SessionLocator],
    handoff: Option<&HandoffCollector>,
    tracker: &mut ProgressTracker,
    on_progress: &mut impl FnMut(&IndexingProgress),
) -> Result<usize> {
    let source: SessionSource = provider.source();
    let is_stale = || !scope.is_current(source);
    let prepare = |session: &SessionLocator, cancelled: &dyn Fn() -> bool| {
        let is_cancelled = || cancelled() || is_stale();
        match handoff {
            Some(handoff) => handoff.prepare(provider, session, &is_cancelled),
            None => prepare_snapshot(provider, session, &is_cancelled).map(|data| (data, None)),
        }
    };
    let mut indexed = 0;
    let outcome = pipeline::prepare_and_write(sessions, &prepare, &is_stale, |batch, prepared| {
        let checkpoint = tracker.checkpoint();
        let result = db.with_transaction(|db| {
            let mut written = 0;
            for (session, result) in batch.iter().zip(prepared) {
                let written_session = result.and_then(|(data, search)| {
                    let info = db.write_prepared_session(&data)?;
                    if let Some(handoff) = handoff {
                        handoff.keep(&data, search);
                    }
                    Ok(info)
                });
                let info = match written_session {
                    Ok(info) => {
                        written += 1;
                        tracker.accumulate(&info);
                        Some(info)
                    }
                    Err(error) => {
                        // SQLITE_FULL/IOERR and RAISE(ROLLBACK) can end the
                        // batch transaction too. Never let later sessions'
                        // savepoints commit alone.
                        if db.conn.is_autocommit() {
                            tracing::error!(session_id = %session.id, error = %error, "Session write ended the batch transaction; batch rolled back");
                            return Err(error);
                        }
                        tracing::warn!(session_id = %session.id, error = %error, "Session snapshot not indexed; retaining previous data");
                        None
                    }
                };
                tracker.increment();
                tracker.emit_if_ready(on_progress, info);
            }
            // The writes above hold the write lock, so a purge that follows a
            // generation bump waits for this commit and then removes its rows.
            if is_stale() {
                return Err(stale_source(source));
            }
            Ok(written)
        });
        match result {
            Ok(written) => indexed += written,
            Err(error) => {
                // None of the batch was committed; stop counting it.
                tracker.restore(checkpoint);
                return Err(error);
            }
        }
        Ok(Flow::Continue)
    })?;
    match outcome {
        Outcome::Finished => Ok(indexed),
        Outcome::Stopped => Err(stale_source(source)),
    }
}
