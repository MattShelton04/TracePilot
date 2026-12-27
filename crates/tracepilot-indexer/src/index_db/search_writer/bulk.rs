//! Full-rebuild bulk write path for `search_content` and `search_fts`.

use rusqlite::params;
use tracepilot_core::ids::SessionId;
use tracepilot_core::provider::SessionSource;

use super::super::IndexDb;
use super::super::batch_insert::batched_insert;
use super::super::session_writer::ensure_same_source;
use super::{SearchContentRow, extractor_version, is_searchable};
use crate::Result;

impl IndexDb {
    /// Bulk-write search content for multiple sessions, bypassing per-row FTS triggers.
    ///
    /// Rebuilds the entire `search_fts` table in a single pass. Prefer
    /// `upsert_search_snapshots` for batched incremental writes so existing rows
    /// are not repeatedly rebuilt.
    pub fn bulk_write_search_content(
        &self,
        session_rows: &[(SessionId, Vec<SearchContentRow>)],
    ) -> Result<usize> {
        self.bulk_write_search_snapshots(SessionSource::Copilot, session_rows, &[], &|| false)
    }

    /// Fails the whole batch if any session belongs to another source; the
    /// caller then retries per session, which skips only the conflict.
    pub(crate) fn bulk_write_search_snapshots(
        &self,
        source: SessionSource,
        session_rows: &[(SessionId, Vec<SearchContentRow>)],
        fingerprints: &[String],
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<usize> {
        let total_start = std::time::Instant::now();
        self.conn.execute_batch("BEGIN")?;

        let result = (|| -> Result<usize> {
            self.conn.execute_batch(
                "DROP TRIGGER IF EXISTS search_content_ai;
                 DROP TRIGGER IF EXISTS search_content_ad;
                 DROP TRIGGER IF EXISTS search_content_au;",
            )?;

            let now = chrono::Utc::now().to_rfc3339();
            let mut total_inserted = 0;

            for (index, (session_id, rows)) in session_rows.iter().enumerate() {
                tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
                ensure_same_source(&self.conn, session_id.as_str(), source)?;
                self.conn
                    .prepare_cached("DELETE FROM search_content WHERE session_id = ?1")?
                    .execute([session_id.as_str()])?;

                let non_empty: Vec<&SearchContentRow> =
                    rows.iter().filter(|r| is_searchable(r)).collect();
                for chunk in non_empty.chunks(200) {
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
                total_inserted += non_empty.len();

                self.conn
                    .prepare_cached(
                        "UPDATE sessions SET search_indexed_at = ?1, search_extractor_version = ?2,
                            search_source_fingerprint = ?4 WHERE id = ?3",
                    )?
                    .execute(params![
                        now,
                        extractor_version(source),
                        session_id.as_str(),
                        fingerprints.get(index)
                    ])?;
            }

            tracepilot_core::parsing::snapshot::check_cancelled(is_cancelled)?;
            self.conn
                .execute_batch("INSERT INTO search_fts(search_fts) VALUES('rebuild');")?;

            self.conn.execute_batch(
                "CREATE TRIGGER search_content_ai AFTER INSERT ON search_content BEGIN
                    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
                 END;
                 CREATE TRIGGER search_content_ad AFTER DELETE ON search_content BEGIN
                    INSERT INTO search_fts(search_fts, rowid, content)
                        VALUES ('delete', old.id, old.content);
                 END;
                 CREATE TRIGGER search_content_au AFTER UPDATE ON search_content BEGIN
                    INSERT INTO search_fts(search_fts, rowid, content)
                        VALUES ('delete', old.id, old.content);
                    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
                 END;",
            )?;

            Ok(total_inserted)
        })();

        let restore_triggers = |conn: &rusqlite::Connection| {
            if let Err(e) = conn.execute_batch(
                "CREATE TRIGGER IF NOT EXISTS search_content_ai AFTER INSERT ON search_content BEGIN
                    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
                 END;
                 CREATE TRIGGER IF NOT EXISTS search_content_ad AFTER DELETE ON search_content BEGIN
                    INSERT INTO search_fts(search_fts, rowid, content)
                        VALUES ('delete', old.id, old.content);
                 END;
                 CREATE TRIGGER IF NOT EXISTS search_content_au AFTER UPDATE ON search_content BEGIN
                    INSERT INTO search_fts(search_fts, rowid, content)
                        VALUES ('delete', old.id, old.content);
                    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
                 END;",
            ) {
                tracing::warn!(error = %e, "Failed to restore FTS triggers after bulk write rollback");
            }
        };

        match result {
            Ok(count) => {
                if let Err(commit_err) = self.conn.execute_batch("COMMIT") {
                    if let Err(rb_err) = self.conn.execute_batch("ROLLBACK") {
                        tracing::warn!(error = %rb_err, "ROLLBACK after failed COMMIT failed");
                    }
                    restore_triggers(&self.conn);
                    return Err(commit_err.into());
                }
                tracing::debug!(
                    inserted = count,
                    sessions = session_rows.len(),
                    elapsed_ms = total_start.elapsed().as_millis(),
                    "Bulk search content write complete"
                );
                Ok(count)
            }
            Err(e) => {
                if let Err(rb_err) = self.conn.execute_batch("ROLLBACK") {
                    tracing::warn!(error = %rb_err, "ROLLBACK after bulk write failure failed");
                }
                restore_triggers(&self.conn);
                Err(e)
            }
        }
    }
}
