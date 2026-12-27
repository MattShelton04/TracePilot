//! Phase 2 search content indexing and rebuild.

use std::path::Path;

use tracepilot_core::ids::SessionId;
use tracepilot_core::provider::{SessionLocator, SessionSource};

use crate::Result;
use crate::index_db;
use crate::index_db::search_writer::SearchContentRow;
use crate::indexing::PassCoverage;
use crate::indexing::inventory::{self, SourcePass};
use crate::indexing::pipeline::{self, Flow};
use crate::indexing::progress::{SearchIndexingProgress, SourceProgress};
use crate::indexing::scope::IndexScope;
use crate::indexing::search_prepare;

/// Index search content for the Copilot sessions under `session_state_dir`
/// (Phase 2 — background). Returns (indexed_count, skipped_count).
pub fn reindex_search_content(
    session_state_dir: &Path,
    index_db_path: &Path,
    on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<(usize, usize)> {
    reindex_search_content_scoped(
        &IndexScope::copilot(session_state_dir),
        index_db_path,
        on_progress,
        is_cancelled,
    )
}

/// Index search content for every source in `scope` that needs it.
///
/// This should be called AFTER Phase 1 (main reindex) completes.
/// Alternates bounded source preparation and transactional search writes.
/// A source whose configuration changes mid-pass is skipped, and its current
/// batch rolled back. Returns (indexed_count, skipped_count).
pub fn reindex_search_content_scoped(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<(usize, usize)> {
    reindex_search_content_covered(scope, index_db_path, on_progress, is_cancelled)
        .map(|pass| (pass.indexed, pass.skipped))
}

/// [`reindex_search_content_scoped`], also reporting whether the pass
/// covered every source and session. A cancelled pass, a source it could not
/// list, or a session it could not write leaves it incomplete.
#[tracing::instrument(skip_all)]
pub fn reindex_search_content_covered(
    scope: &IndexScope,
    index_db_path: &Path,
    mut on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<PassCoverage> {
    let phase2_start = std::time::Instant::now();
    let discovery = inventory::discover(scope, &is_cancelled);
    if is_cancelled() {
        return Ok(PassCoverage::incomplete(0, 0));
    }
    let passes = discovery?;
    let db = index_db::IndexDb::open_or_create(index_db_path)?;
    let total = passes.iter().map(|pass| pass.sessions.len()).sum();
    tracing::debug!(
        sessions = total,
        "Phase 2: starting search content indexing"
    );

    // Step 1: Collect sessions needing search reindex (1 SQL query +
    // parallel filesystem fingerprinting).
    let stored_map = db.load_search_staleness_map()?;
    let mut to_index = Vec::with_capacity(passes.len());
    let mut skipped = 0;
    for pass in &passes {
        if is_cancelled() {
            tracing::info!(skipped, "Search indexing cancelled during staleness check");
            return Ok(PassCoverage::incomplete(0, skipped));
        }
        let source = pass.provider.source();
        let min_version = index_db::IndexDb::search_extractor_version(source);
        let provider = pass.provider.as_ref();
        let check_one = |session: &SessionLocator| -> bool {
            let stored = stored_map.get(session.id.as_str());
            if let Some((fp, version)) = stored
                && (fp.is_none() || *version < min_version)
            {
                return true;
            }
            let Ok(current) = provider
                .fingerprint(session)
                .and_then(|fp| provider.stored_search_fingerprint(&fp))
            else {
                return true;
            };
            stored.is_some_and(|(fp, _)| fp.as_deref() != Some(current.as_str()))
        };

        let mut stale = Vec::new();
        for chunk in pass.sessions.chunks(64) {
            if is_cancelled() {
                tracing::info!(skipped, "Search indexing cancelled during staleness check");
                return Ok(PassCoverage::incomplete(0, skipped));
            }
            let decisions: Vec<bool> = if chunk.len() >= 16 {
                use rayon::prelude::*;
                chunk.par_iter().map(check_one).collect()
            } else {
                chunk.iter().map(check_one).collect()
            };
            for (session, is_stale) in chunk.iter().zip(decisions) {
                if is_stale {
                    stale.push(session);
                } else {
                    skipped += 1;
                }
            }
        }
        to_index.push(stale);
    }

    tracing::debug!(
        to_index = to_index.iter().map(Vec::len).sum::<usize>(),
        skipped,
        total,
        "Search reindex: staleness check complete"
    );

    if to_index.iter().all(Vec::is_empty) {
        on_progress(&SearchIndexingProgress {
            current: total,
            total,
            source: None,
        });
        return Ok(PassCoverage::new(scope, passes.len(), total, 0, skipped, 0));
    }

    let mut indexed = 0;
    let mut processed = skipped;
    for (pass, stale) in passes.iter().zip(&to_index) {
        let mut progress = SourceProgress {
            source: pass.provider.source(),
            current: pass.sessions.len() - stale.len(),
            total: pass.sessions.len(),
        };
        let (written, cancelled) = index_source(&db, scope, pass, stale, &is_cancelled, |batch| {
            processed += batch;
            progress.current += batch;
            on_progress(&SearchIndexingProgress {
                current: processed,
                total,
                source: Some(progress),
            });
        })?;
        indexed += written;
        if cancelled {
            return Ok(PassCoverage::incomplete(indexed, skipped));
        }
        if progress.current < progress.total {
            // The source went stale; count what it left as processed.
            processed += progress.total - progress.current;
            progress.current = progress.total;
            on_progress(&SearchIndexingProgress {
                current: processed,
                total,
                source: Some(progress),
            });
        }
    }

    // Time-gated maintenance: fires on the first indexing pass after startup
    // (4-hour throttle), complete no-op during subsequent auto-refresh cycles.
    // With incremental auto_vacuum, freed pages are reused naturally.
    db.maintenance();

    tracing::debug!(
        indexed,
        skipped,
        total,
        elapsed_ms = phase2_start.elapsed().as_millis(),
        "Phase 2 complete"
    );

    Ok(PassCoverage::new(
        scope,
        passes.len(),
        total,
        indexed,
        skipped,
        0,
    ))
}

/// Keep only a bounded number of source batches resident (see [`pipeline`]).
/// The calling thread polls cancellation and writes each batch once prepared while
/// workers parse and extract the next ones.
///
/// Returns the sessions committed and whether the pass was cancelled. Stops
/// early, without failing, when the source's configuration changes.
fn index_source(
    db: &index_db::IndexDb,
    scope: &IndexScope,
    pass: &SourcePass,
    sessions: &[&SessionLocator],
    is_cancelled: &impl Fn() -> bool,
    mut on_batch: impl FnMut(usize),
) -> Result<(usize, bool)> {
    let source = pass.provider.source();
    // Writers check this after their writes and before committing.
    let stop = || is_cancelled() || !scope.is_current(source);
    let prepare = |session: &SessionLocator, cancelled: &dyn Fn() -> bool| {
        search_prepare::prepare_search(&pass.provider, session, &cancelled)
    };
    let mut indexed = 0;
    pipeline::prepare_and_write(sessions, &prepare, &stop, |batch, results| {
        let mut prepared = Vec::with_capacity(batch.len());
        let mut fingerprints = Vec::with_capacity(batch.len());
        for (session, result) in batch.iter().zip(results) {
            match result {
                Ok(snapshot) => {
                    prepared.push((snapshot.session_id, snapshot.rows));
                    fingerprints.push(snapshot.fingerprint);
                }
                Err(error) => tracing::warn!(session_id = %session.id, error = %error,
                    "Search snapshot not indexed; retaining previous content"),
            }
        }
        indexed += write_batch(db, source, &prepared, &fingerprints, &stop)?;
        if stop() {
            return Ok(Flow::Stop);
        }
        on_batch(batch.len());
        Ok(Flow::Continue)
    })?;
    Ok((indexed, is_cancelled()))
}

/// Minimum session count (or row count for multi-session batches of large
/// transcripts capped by `MAX_SOURCE_BYTES`) for coalescing a shared
/// search-write transaction. Tiny batches commit per session so cancellation
/// preserves earlier commits and releases SQLite/FTS write state.
const BATCH_COALESCE_MIN_SESSIONS: usize = 10;
const BATCH_COALESCE_MIN_ROWS: usize = 2_000;

/// Write one prepared batch using batch-scoped FTS5 sync (O(batch) sequential
/// rowid insert without rebuilding existing FTS rows across batches).
fn write_batch(
    db: &index_db::IndexDb,
    source: SessionSource,
    prepared: &[(SessionId, Vec<SearchContentRow>)],
    fingerprints: &[String],
    stop: &impl Fn() -> bool,
) -> Result<usize> {
    let total_rows: usize = prepared.iter().map(|(_, rows)| rows.len()).sum();
    if prepared.len() >= BATCH_COALESCE_MIN_SESSIONS
        || (prepared.len() > 1 && total_rows >= BATCH_COALESCE_MIN_ROWS)
    {
        return Ok(
            match db.upsert_search_snapshots(source, prepared, fingerprints, stop) {
                Ok(count) => count,
                Err(error) => {
                    tracing::warn!(error = %error,
                        "Search batch not committed; retaining previous content");
                    0
                }
            },
        );
    }
    let mut indexed = 0;
    for ((session_id, rows), fingerprint) in prepared.iter().zip(fingerprints) {
        if stop() {
            break;
        }
        match db.upsert_search_snapshot(source, session_id, rows, Some(fingerprint), stop) {
            Ok(_) => indexed += 1,
            Err(error) => tracing::warn!(session_id = %session_id, error = %error,
                "Search content not written; retaining previous content"),
        }
    }
    Ok(indexed)
}

/// Full rebuild of the Copilot sessions under `session_state_dir`.
pub fn rebuild_search_content(
    session_state_dir: &Path,
    index_db_path: &Path,
    on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<(usize, usize)> {
    rebuild_search_content_scoped(
        &IndexScope::copilot(session_state_dir),
        index_db_path,
        on_progress,
        is_cancelled,
    )
}

/// Full rebuild: invalidate freshness, then atomically replace each complete snapshot.
pub fn rebuild_search_content_scoped(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<(usize, usize)> {
    rebuild_search_content_covered(scope, index_db_path, on_progress, is_cancelled)
        .map(|pass| (pass.indexed, pass.skipped))
}

/// [`rebuild_search_content_scoped`], also reporting the pass's coverage.
#[tracing::instrument(skip_all)]
pub fn rebuild_search_content_covered(
    scope: &IndexScope,
    index_db_path: &Path,
    on_progress: impl FnMut(&SearchIndexingProgress),
    is_cancelled: impl Fn() -> bool,
) -> Result<PassCoverage> {
    let db = index_db::IndexDb::open_or_create(index_db_path)?;
    db.invalidate_search_content()?;
    drop(db);

    let result = reindex_search_content_covered(scope, index_db_path, on_progress, is_cancelled);

    // Force full maintenance after rebuild — clear_search_content frees many
    // pages that should be reclaimed immediately, not deferred to next startup.
    if let Ok(db) = index_db::IndexDb::open_or_create(index_db_path) {
        db.maintenance_force();
    }

    result
}
