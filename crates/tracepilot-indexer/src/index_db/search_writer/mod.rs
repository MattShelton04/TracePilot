//! Deep FTS content extraction and writing.
//!
//! Extracts searchable content from session events into `search_content` rows.
//! Each row represents one searchable chunk (a message, tool call, error, etc.)
//! with a content type, turn number, and event index for deep-linking.
//!
//! Decomposed into focused sub-modules:
//! - `content_extraction` — Pure event→row mapping (`extract_search_content`)
//! - `tool_extraction` — Tool-specific JSON→text extractors and JSON flatteners
//! - `text` — Which row text the `search_content` CHECK accepts

mod bulk;
mod content_extraction;
mod diff;
#[cfg(test)]
mod tests;
mod text;
mod tool_extraction;

use text::is_searchable;
pub(crate) use text::strip_nul;

use super::batch_insert::batched_insert;

use crate::Result;
use rusqlite::params;
use std::path::Path;
use tracepilot_core::ids::SessionId;
use tracepilot_core::provider::{SessionLocator, SessionProvider, SessionSource};

use super::IndexDb;
use super::session_writer::ensure_same_source;

// Re-export the public extraction function so external callers
// (e.g. lib.rs) can continue using `search_writer::extract_search_content`.
pub use content_extraction::extract_search_content;
pub(crate) use content_extraction::extract_search_content_cancellable;

/// Bump when extraction logic changes (new content types, field mapping, etc.)
/// to force re-indexing even when events.jsonl hasn't changed.
///
/// v5: a tool result is its `content` text (plus a differing
/// `detailedContent`), not `content: …` key-value lines.
pub const CURRENT_EXTRACTOR_VERSION: i64 = 5;

/// The search version of Claude Code sessions, bumped on its own so Copilot
/// search content is not re-extracted when only the Claude translation
/// changes. Never below [`CURRENT_EXTRACTOR_VERSION`].
///
/// v5: ToolSearch results are the loaded tool names, not `[tool_reference]`.
/// v6: a task notification that wakes the session is indexed as its readable
/// line, not the `<task-notification>` XML.
/// v7: a backgrounded shell's arguments carry its `shellId` and background mode.
/// v8: tool rows carry the native tool name (`nativeToolName` metadata).
/// v9: a notification wake's lines are a system message, not a user message.
/// v10: tool results drop their key names, as Copilot's v5 does.
const CLAUDE_CODE_EXTRACTOR_VERSION: i64 = 10;

/// The FTS + facet insert trigger, as migration 27 defines it.
const INSERT_TRIGGER: &str =
    "CREATE TRIGGER IF NOT EXISTS search_content_ai AFTER INSERT ON search_content BEGIN
        INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
        INSERT INTO session_search_facets(session_id, content_type, tool_name, row_count)
            VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), 1)
            ON CONFLICT(session_id, content_type, tool_name)
            DO UPDATE SET row_count = row_count + 1;
     END;";

/// All three `search_content` sync triggers, as migration 27 defines them.
pub(super) const ALL_TRIGGERS: &str =
    "CREATE TRIGGER IF NOT EXISTS search_content_ai AFTER INSERT ON search_content BEGIN
        INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
        INSERT INTO session_search_facets(session_id, content_type, tool_name, row_count)
            VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), 1)
            ON CONFLICT(session_id, content_type, tool_name)
            DO UPDATE SET row_count = row_count + 1;
     END;
     CREATE TRIGGER IF NOT EXISTS search_content_ad AFTER DELETE ON search_content BEGIN
        INSERT INTO search_fts(search_fts, rowid, content)
            VALUES ('delete', old.id, old.content);
        UPDATE session_search_facets
            SET row_count = row_count - 1
            WHERE session_id = old.session_id
              AND content_type = old.content_type
              AND tool_name = COALESCE(old.tool_name, '');
        DELETE FROM session_search_facets
            WHERE session_id = old.session_id
              AND content_type = old.content_type
              AND tool_name = COALESCE(old.tool_name, '')
              AND row_count <= 0;
     END;
     CREATE TRIGGER IF NOT EXISTS search_content_au AFTER UPDATE ON search_content BEGIN
        INSERT INTO search_fts(search_fts, rowid, content)
            VALUES ('delete', old.id, old.content);
        INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
        UPDATE session_search_facets
            SET row_count = row_count - 1
            WHERE session_id = old.session_id
              AND content_type = old.content_type
              AND tool_name = COALESCE(old.tool_name, '');
        DELETE FROM session_search_facets
            WHERE session_id = old.session_id
              AND content_type = old.content_type
              AND tool_name = COALESCE(old.tool_name, '')
              AND row_count <= 0;
        INSERT INTO session_search_facets(session_id, content_type, tool_name, row_count)
            VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), 1)
            ON CONFLICT(session_id, content_type, tool_name)
            DO UPDATE SET row_count = row_count + 1;
     END;";

/// Fold newly inserted `search_content` rows into `session_search_facets` in
/// one compact upsert per `(content_type, tool_name)` while `search_content_ai`
/// is suppressed for batch writes.
pub(super) fn add_session_search_facets(
    conn: &rusqlite::Connection,
    session_id: &str,
    rows: &[&SearchContentRow],
) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut counts: std::collections::HashMap<(&'static str, &str), i64> =
        std::collections::HashMap::with_capacity(16);
    for row in rows {
        let tool = row.tool_name.as_deref().unwrap_or("");
        *counts.entry((row.content_type, tool)).or_insert(0) += 1;
    }
    let mut stmt = conn.prepare_cached(
        "INSERT INTO session_search_facets(session_id, content_type, tool_name, row_count)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(session_id, content_type, tool_name)
         DO UPDATE SET row_count = row_count + excluded.row_count",
    )?;
    for ((content_type, tool_name), count) in counts {
        stmt.execute(params![session_id, content_type, tool_name, count])?;
    }
    Ok(())
}

fn extractor_version(source: SessionSource) -> i64 {
    match source {
        SessionSource::ClaudeCode => CLAUDE_CODE_EXTRACTOR_VERSION.max(CURRENT_EXTRACTOR_VERSION),
        SessionSource::Copilot => CURRENT_EXTRACTOR_VERSION,
    }
}

/// A single row to be inserted into `search_content`.
#[derive(Debug)]
pub struct SearchContentRow {
    pub session_id: String,
    pub content_type: &'static str,
    pub turn_number: Option<i64>,
    pub event_index: i64,
    pub timestamp_unix: Option<i64>,
    pub tool_name: Option<String>,
    pub content: String,
    pub metadata_json: Option<String>,
}

impl IndexDb {
    /// Check whether the Copilot session at `session_path` needs its search
    /// content re-indexed.
    pub fn needs_search_reindex(&self, session_id: &SessionId, session_path: &Path) -> bool {
        let (provider, mut locator) = super::session_writer::copilot_session(session_path);
        locator.id = session_id.clone();
        self.search_is_stale(provider.as_ref(), &locator)
    }

    /// Whether the files search content comes from changed since it was
    /// extracted, or the extractor version was bumped.
    pub(crate) fn search_is_stale(
        &self,
        provider: &dyn SessionProvider,
        locator: &SessionLocator,
    ) -> bool {
        let stored = self.conn.query_row(
            "SELECT CASE WHEN search_indexed_at IS NULL THEN NULL ELSE search_source_fingerprint END,
                    search_extractor_version FROM sessions WHERE id = ?1",
            [locator.id.as_str()],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<i64>>(1)?)),
        );
        if stored.as_ref().is_ok_and(|(source, version)| {
            source.is_none() || version.unwrap_or(0) < extractor_version(provider.source())
        }) {
            return true;
        }
        // Missing or unreadable rows historically return false after a successful
        // fingerprint, but provider errors still mean stale. Keep that fallback.
        let Ok(current) = provider
            .fingerprint(locator)
            .and_then(|fingerprint| provider.stored_search_fingerprint(&fingerprint))
        else {
            return true;
        };
        stored.is_ok_and(|(source, _)| source.as_deref() != Some(current.as_str()))
    }

    /// Load `(search_source_fingerprint, search_extractor_version)` for every
    /// indexed session in one query so Phase 2 avoids N+1 SQLite lookups while
    /// preserving exact `WHERE id = ?1` semantics (including cross-source IDs).
    pub(crate) fn load_search_staleness_map(
        &self,
    ) -> Result<std::collections::HashMap<String, (Option<String>, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,
                    CASE WHEN search_indexed_at IS NULL THEN NULL ELSE search_source_fingerprint END,
                    COALESCE(search_extractor_version, 0)
             FROM sessions",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, Option<String>>(1)?, row.get::<_, i64>(2)?),
            ))
        })?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (id, val) = row?;
            map.insert(id, val);
        }
        Ok(map)
    }

    pub(crate) fn search_extractor_version(source: SessionSource) -> i64 {
        extractor_version(source)
    }

    /// Index search content for a single Copilot session.
    /// Deletes existing content and inserts new rows, all within a transaction.
    pub fn upsert_search_content(
        &self,
        session_id: &SessionId,
        rows: &[SearchContentRow],
    ) -> Result<usize> {
        self.upsert_search_snapshot(SessionSource::Copilot, session_id, rows, None, &|| false)
    }

    /// Commit one bounded preparation batch together to amortize commit and
    /// FTS5 write cost: suppresses `search_content_ai` once for the batch,
    /// isolates each session in a savepoint so individual failures keep their
    /// last-good rows, then indexes all newly inserted rows into `search_fts`
    /// in a single sequential `ORDER BY id` pass before restoring the trigger.
    pub(crate) fn upsert_search_snapshots(
        &self,
        source: SessionSource,
        session_rows: &[(SessionId, Vec<SearchContentRow>)],
        fingerprints: &[String],
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<usize> {
        if session_rows.is_empty() {
            return Ok(0);
        }
        let transaction = self.conn.unchecked_transaction()?;
        let previous_max: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(id), 0) FROM search_content",
            [],
            |row| row.get(0),
        )?;
        self.conn
            .execute_batch("DROP TRIGGER IF EXISTS search_content_ai;")?;

        let mut indexed = 0;
        let mut added_any = false;
        for ((session_id, rows), fingerprint) in session_rows.iter().zip(fingerprints) {
            tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
            self.conn.execute_batch("SAVEPOINT upsert_search")?;
            match self.write_search_snapshot_inner(
                source,
                session_id,
                rows,
                Some(fingerprint),
                is_cancelled,
                false,
            ) {
                Ok((_, added)) => {
                    self.conn.execute_batch("RELEASE upsert_search")?;
                    indexed += 1;
                    added_any |= added > 0;
                }
                Err(error) => {
                    if self.conn.is_autocommit() {
                        return Err(error);
                    }
                    if let Err(rb_err) = self.conn.execute_batch("ROLLBACK TO upsert_search") {
                        tracing::warn!(error = %rb_err, "ROLLBACK TO upsert_search failed");
                    }
                    if let Err(rel_err) = self.conn.execute_batch("RELEASE upsert_search") {
                        tracing::warn!(error = %rel_err, "RELEASE upsert_search failed");
                    }
                    tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
                    tracing::warn!(session_id = %session_id, error = %error,
                        "Search content not written; retaining previous content");
                }
            }
        }
        tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
        if added_any {
            self.conn.execute(
                "INSERT INTO search_fts(rowid, content)
                 SELECT id, content FROM search_content WHERE id > ?1 ORDER BY id",
                [previous_max],
            )?;
        }
        self.conn.execute_batch(INSERT_TRIGGER)?;
        transaction.commit()?;
        Ok(indexed)
    }

    pub(crate) fn upsert_search_snapshot(
        &self,
        source: SessionSource,
        session_id: &SessionId,
        rows: &[SearchContentRow],
        source_fingerprint: Option<&str>,
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<usize> {
        if self.conn.is_autocommit() {
            // An extra savepoint would retain a temp_store=MEMORY rollback
            // subjournal across all statements of a large session replacement.
            // A standalone RAII transaction already provides atomic rollback.
            let transaction = self.conn.unchecked_transaction()?;
            let (count, _) = self.write_search_snapshot_inner(
                source,
                session_id,
                rows,
                source_fingerprint,
                is_cancelled,
                true,
            )?;
            tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
            transaction.commit()?;
            return Ok(count);
        }

        // A shared batch needs session-level isolation inside its transaction.
        self.conn.execute_batch("SAVEPOINT upsert_search")?;
        match self.write_search_snapshot_inner(
            source,
            session_id,
            rows,
            source_fingerprint,
            is_cancelled,
            true,
        ) {
            Ok((count, _)) => {
                self.conn.execute_batch("RELEASE upsert_search")?;
                Ok(count)
            }
            Err(e) => {
                // best-effort rollback/release: the primary error `e` is propagated regardless.
                if let Err(rb_err) = self.conn.execute_batch("ROLLBACK TO upsert_search") {
                    tracing::warn!(error = %rb_err, "ROLLBACK TO upsert_search failed");
                }
                if let Err(rel_err) = self.conn.execute_batch("RELEASE upsert_search") {
                    tracing::warn!(error = %rel_err, "RELEASE upsert_search failed");
                }
                Err(e)
            }
        }
    }

    /// Replace one snapshot inside the transaction owned by the caller.
    /// When `manage_fts_trigger` is false, the caller has already dropped
    /// `search_content_ai` and will sync `search_fts` once for the whole batch.
    fn write_search_snapshot_inner(
        &self,
        source: SessionSource,
        session_id: &SessionId,
        rows: &[SearchContentRow],
        source_fingerprint: Option<&str>,
        is_cancelled: &impl Fn() -> bool,
        manage_fts_trigger: bool,
    ) -> Result<(usize, usize)> {
        ensure_same_source(&self.conn, session_id.as_str(), source)?;
        let non_empty: Vec<&SearchContentRow> = rows.iter().filter(|r| is_searchable(r)).collect();
        // A growing session keeps its stored rows and adds the new ones.
        let kept = self.delete_changed_search_rows(session_id, &non_empty)?;
        tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
        let added = &non_empty[kept..];
        if added.is_empty() {
            let count =
                self.mark_search_indexed(source, session_id, source_fingerprint, non_empty.len())?;
            return Ok((count, 0));
        }
        let previous_max: i64 = if manage_fts_trigger {
            let max = self.conn.query_row(
                "SELECT COALESCE(MAX(id), 0) FROM search_content",
                [],
                |row| row.get(0),
            )?;
            self.conn
                .execute_batch("DROP TRIGGER IF EXISTS search_content_ai;")?;
            max
        } else {
            0
        };
        // Exact multiple of BATCH_CHUNK_SIZE (100) avoids a partial-chunk
        // statement prepare on every slice boundary.
        for chunk in added.chunks(200) {
            tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
            batched_insert(
                &self.conn,
                "INSERT INTO search_content \
                (session_id, content_type, turn_number, event_index, \
                 timestamp_unix, tool_name, content, metadata_json) VALUES",
                8,
                chunk,
                |row, params| {
                    params.push(&row.session_id);
                    params.push(&row.content_type as &dyn rusqlite::ToSql);
                    params.push(&row.turn_number);
                    params.push(&row.event_index);
                    params.push(&row.timestamp_unix);
                    params.push(&row.tool_name);
                    params.push(&row.content);
                    params.push(&row.metadata_json);
                },
            )?;
        }
        add_session_search_facets(&self.conn, session_id.as_str(), added)?;
        tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
        if manage_fts_trigger {
            // AUTOINCREMENT ids: this session's rows are exactly those above the
            // previous maximum, and rowid order keeps FTS5 writes sequential.
            self.conn.execute(
                "INSERT INTO search_fts(rowid, content)
                 SELECT id, content FROM search_content WHERE id > ?1 ORDER BY id",
                [previous_max],
            )?;
            self.conn.execute_batch(INSERT_TRIGGER)?;
        }
        let count =
            self.mark_search_indexed(source, session_id, source_fingerprint, non_empty.len())?;
        Ok((count, added.len()))
    }

    fn mark_search_indexed(
        &self,
        source: SessionSource,
        session_id: &SessionId,
        source_fingerprint: Option<&str>,
        count: usize,
    ) -> Result<usize> {
        let now = chrono::Utc::now().to_rfc3339();
        let mut stmt = self.conn.prepare_cached(
            "UPDATE sessions SET search_indexed_at = ?1, search_extractor_version = ?2,
                search_source_fingerprint = ?4 WHERE id = ?3",
        )?;
        stmt.execute(params![
            now,
            extractor_version(source),
            session_id.as_str(),
            source_fingerprint
        ])?;
        Ok(count)
    }

    /// Request a rebuild without deleting last-good content before source reads.
    pub(crate) fn invalidate_search_content(&self) -> Result<()> {
        self.conn
            .execute("UPDATE sessions SET search_source_fingerprint = NULL", [])?;
        Ok(())
    }

    /// Clear all search content and reset search_indexed_at for all sessions.
    pub fn clear_search_content(&self) -> Result<()> {
        self.conn.execute_batch(
            "BEGIN;
             DELETE FROM search_content;
             DELETE FROM session_search_facets;
             UPDATE sessions SET search_indexed_at = NULL, search_extractor_version = 0,
                search_source_fingerprint = NULL;
             COMMIT;",
        )?;
        Ok(())
    }
}
