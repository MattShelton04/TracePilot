//! Fast facet and count paths backed by `session_search_facets` (browse mode)
//! and single-pass FTS5 aggregation (full-text mode).

use std::collections::HashMap;

use rusqlite::types::{ToSql, ValueRef};
use rusqlite::{OptionalExtension, params_from_iter};
use tracepilot_core::provider::SessionSource;
use tracepilot_core::utils::sqlite::build_in_placeholders;

use super::{SearchFacets, SearchFilters};
use crate::Result;
use crate::index_db::IndexDb;
use crate::index_db::helpers::RepositoryScope;

/// Precomputed per-session metadata for single-pass facet accumulation.
struct SessionFacetMeta {
    idx: usize,
    repository: Option<String>,
    matches_repo: bool,
    matches_source: bool,
}

impl SessionFacetMeta {
    fn from_fields(
        idx: usize,
        repository: Option<String>,
        cwd: Option<&str>,
        source: &str,
        repositories: Option<&RepositoryScope>,
        filter_source: Option<SessionSource>,
    ) -> Self {
        let matches_repo =
            repositories.is_none_or(|scope| scope.matches(repository.as_deref(), cwd));
        let matches_source = filter_source.is_none_or(|wanted| source == wanted.as_str());
        Self {
            idx,
            repository,
            matches_repo,
            matches_source,
        }
    }
}

/// Accumulates all four self-excluding facet dimensions in a single pass.
struct FacetAccumulator {
    by_content_type: HashMap<String, i64>,
    by_repository: HashMap<String, i64>,
    by_tool_name: HashMap<String, i64>,
    total_matches: i64,
    seen_sessions: Vec<bool>,
    session_count: i64,
}

impl FacetAccumulator {
    fn with_session_capacity(sessions: usize) -> Self {
        Self {
            by_content_type: HashMap::with_capacity(12),
            by_repository: HashMap::with_capacity(32),
            by_tool_name: HashMap::with_capacity(32),
            total_matches: 0,
            seen_sessions: vec![false; sessions],
            session_count: 0,
        }
    }

    #[inline]
    fn add_row(
        &mut self,
        meta: &SessionFacetMeta,
        content_type: &str,
        tool_name: Option<&str>,
        delta: i64,
        filters: &SearchFilters,
    ) {
        if !meta.matches_source {
            return;
        }
        let m_type = filters.content_types.is_empty()
            || filters.content_types.iter().any(|c| c == content_type);
        let m_repo = meta.matches_repo;
        let m_tool = filters.tool_names.is_empty()
            || tool_name.is_some_and(|t| filters.tool_names.iter().any(|f| f == t));

        if m_repo && m_tool {
            add_count(&mut self.by_content_type, content_type, delta);
        }
        if m_type
            && m_tool
            && let Some(repo) = meta.repository.as_deref()
        {
            add_count(&mut self.by_repository, repo, delta);
        }
        if m_type
            && m_repo
            && let Some(tool) = tool_name
        {
            add_count(&mut self.by_tool_name, tool, delta);
        }
        if m_type && m_repo && m_tool {
            self.total_matches += delta;
            if meta.idx >= self.seen_sessions.len() {
                self.seen_sessions.resize(meta.idx + 1, false);
            }
            if !self.seen_sessions[meta.idx] {
                self.seen_sessions[meta.idx] = true;
                self.session_count += 1;
            }
        }
    }

    fn finish(self) -> SearchFacets {
        SearchFacets {
            by_content_type: sort_facets(self.by_content_type, None),
            by_repository: sort_facets(self.by_repository, Some(20)),
            by_tool_name: sort_facets(self.by_tool_name, Some(20)),
            total_matches: self.total_matches,
            session_count: self.session_count,
        }
    }
}

#[inline]
fn add_count(map: &mut HashMap<String, i64>, key: &str, delta: i64) {
    if let Some(count) = map.get_mut(key) {
        *count += delta;
    } else {
        map.insert(key.to_owned(), delta);
    }
}

/// Sort descending by count, breaking ties deterministically by ascending
/// UTF-8 key order (`ORDER BY COUNT(*) DESC, col ASC`).
fn sort_facets(map: HashMap<String, i64>, limit: Option<usize>) -> Vec<(String, i64)> {
    let mut entries: Vec<(String, i64)> = map.into_iter().collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if let Some(n) = limit {
        entries.truncate(n);
    }
    entries
}

impl IndexDb {
    /// Whether this database has the migration 27 `session_search_facets`
    /// rollup table (false on unmigrated read-only fixtures or minimal tests).
    pub(super) fn has_search_facets_table(&self) -> bool {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_search_facets'",
            )
            .and_then(|mut stmt| stmt.query_row([], |_| Ok(())).optional())
            .ok()
            .flatten()
            .is_some()
    }

    /// Whether a named index exists on this connection (guards `INDEXED BY`
    /// hints against minimal custom test fixtures).
    pub(super) fn has_named_index(&self, name: &str) -> bool {
        self.conn
            .prepare_cached("SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1")
            .and_then(|mut stmt| stmt.query_row([name], |_| Ok(())).optional())
            .ok()
            .flatten()
            .is_some()
    }

    /// Whether browse-mode filters can be satisfied directly from
    /// `session_search_facets` without scanning `search_content`.
    pub(super) fn can_use_facet_rollup(&self, filters: &SearchFilters) -> bool {
        filters.date_from_unix.is_none()
            && filters.date_to_unix.is_none()
            && !filters.tool_names.iter().any(String::is_empty)
            && self.has_search_facets_table()
    }

    /// Browse-mode row count served from `session_search_facets`.
    pub(super) fn query_count_from_facets(
        &self,
        filters: &SearchFilters,
        repositories: Option<&RepositoryScope>,
    ) -> Result<i64> {
        let join_sessions = repositories.is_some() || filters.source.is_some();
        let mut sql =
            String::from("SELECT COALESCE(SUM(f.row_count), 0) FROM session_search_facets f");
        if join_sessions {
            sql.push_str(" JOIN sessions s ON s.id = f.session_id");
        }
        let mut clauses: Vec<String> = Vec::new();
        let mut params: Vec<Box<dyn ToSql>> = Vec::new();

        if !filters.content_types.is_empty() {
            clauses.push(format!(
                "f.content_type IN ({})",
                build_in_placeholders(filters.content_types.len())
            ));
            for ct in &filters.content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if !filters.exclude_content_types.is_empty() {
            clauses.push(format!(
                "f.content_type NOT IN ({})",
                build_in_placeholders(filters.exclude_content_types.len())
            ));
            for ct in &filters.exclude_content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if !filters.tool_names.is_empty() {
            clauses.push(format!(
                "f.tool_name IN ({})",
                build_in_placeholders(filters.tool_names.len())
            ));
            for tool in &filters.tool_names {
                params.push(Box::new(tool.clone()));
            }
        }
        if let Some(ref sid) = filters.session_id {
            clauses.push("f.session_id = ?".to_string());
            params.push(Box::new(sid.clone()));
        }
        if let Some(scope) = repositories {
            let (cond, values) = scope.condition();
            clauses.push(cond);
            for value in values {
                params.push(Box::new(value));
            }
        }
        if let Some(source) = filters.source {
            clauses.push("s.source = ?".to_string());
            params.push(Box::new(source.as_str()));
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }

        let count: i64 = self.conn.query_row(
            &sql,
            params_from_iter(params.iter().map(|p| p.as_ref())),
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Browse-mode facets computed in one scan of `session_search_facets`.
    pub(super) fn browse_facets_from_rollup(
        &self,
        filters: &SearchFilters,
        repositories: Option<&RepositoryScope>,
    ) -> Result<SearchFacets> {
        let mut sessions: HashMap<String, SessionFacetMeta> = HashMap::new();
        if let Some(ref sid) = filters.session_id {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT repository, cwd, source FROM sessions WHERE id = ?1")?;
            if let Some((repo, cwd, source)) = stmt
                .query_row([sid.as_str()], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .optional()?
            {
                sessions.insert(
                    sid.clone(),
                    SessionFacetMeta::from_fields(
                        0,
                        repo,
                        cwd.as_deref(),
                        &source,
                        repositories,
                        filters.source,
                    ),
                );
            }
        } else {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT id, repository, cwd, source FROM sessions")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            for (idx, row) in rows.enumerate() {
                let (id, repo, cwd, source) = row?;
                sessions.insert(
                    id,
                    SessionFacetMeta::from_fields(
                        idx,
                        repo,
                        cwd.as_deref(),
                        &source,
                        repositories,
                        filters.source,
                    ),
                );
            }
        }

        let mut acc = FacetAccumulator::with_session_capacity(sessions.len());
        let mut sql = String::from(
            "SELECT session_id, content_type, tool_name, row_count FROM session_search_facets",
        );
        let mut params: Vec<Box<dyn ToSql>> = Vec::new();
        let mut clauses: Vec<String> = Vec::new();
        if let Some(ref sid) = filters.session_id {
            clauses.push("session_id = ?".to_string());
            params.push(Box::new(sid.clone()));
        }
        if !filters.exclude_content_types.is_empty() {
            clauses.push(format!(
                "content_type NOT IN ({})",
                build_in_placeholders(filters.exclude_content_types.len())
            ));
            for ct in &filters.exclude_content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }

        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter().map(|p| p.as_ref())))?;
        let mut last_sid = String::new();
        let mut last_meta: Option<&SessionFacetMeta> = None;

        while let Some(row) = rows.next()? {
            let sid = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            if last_meta.is_none() || sid != last_sid.as_str() {
                last_sid.clear();
                last_sid.push_str(sid);
                last_meta = sessions.get(sid);
            }
            let Some(meta) = last_meta else {
                continue;
            };
            let content_type = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
            let tool_raw = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
            let tool_name = (!tool_raw.is_empty()).then_some(tool_raw);
            let count = row.get::<_, i64>(3)?;
            acc.add_row(meta, content_type, tool_name, count, filters);
        }

        Ok(acc.finish())
    }

    /// FTS-mode facets computed in one `search_fts MATCH ?` scan instead of
    /// four separate FTS queries, with lazy per-session metadata caching so
    /// rare queries avoid scanning `sessions` and common queries avoid 300k
    /// SQLite join lookups.
    pub(super) fn fts_facets_single_pass(
        &self,
        sanitized_query: &str,
        filters: &SearchFilters,
        repositories: Option<&RepositoryScope>,
    ) -> Result<SearchFacets> {
        let mut sql = String::from(
            "SELECT sc.session_id, sc.content_type, sc.tool_name \
             FROM search_fts \
             JOIN search_content sc ON sc.id = search_fts.rowid \
             WHERE search_fts MATCH ?",
        );
        let mut params: Vec<Box<dyn ToSql>> = vec![Box::new(sanitized_query.to_string())];

        if !filters.exclude_content_types.is_empty() {
            sql.push_str(&format!(
                " AND sc.content_type NOT IN ({})",
                build_in_placeholders(filters.exclude_content_types.len())
            ));
            for ct in &filters.exclude_content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if let Some(ref sid) = filters.session_id {
            sql.push_str(" AND sc.session_id = ?");
            params.push(Box::new(sid.clone()));
        }
        if let Some(from_unix) = filters.date_from_unix {
            sql.push_str(" AND sc.timestamp_unix >= ?");
            params.push(Box::new(from_unix));
        }
        if let Some(to_unix) = filters.date_to_unix {
            sql.push_str(" AND sc.timestamp_unix <= ?");
            params.push(Box::new(to_unix));
        }

        let mut session_stmt = self
            .conn
            .prepare_cached("SELECT repository, cwd, source FROM sessions WHERE id = ?1")?;
        let mut session_metas: Vec<SessionFacetMeta> = Vec::with_capacity(64);
        let mut session_indices: HashMap<String, Option<usize>> = HashMap::new();

        let mut acc = FacetAccumulator::with_session_capacity(64);
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter().map(|p| p.as_ref())))?;

        let mut last_sid = String::new();
        let mut last_has_sid = false;
        let mut last_meta_idx: Option<usize> = None;

        while let Some(row) = rows.next()? {
            let sid = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            if !last_has_sid || sid != last_sid.as_str() {
                last_sid.clear();
                last_sid.push_str(sid);
                last_has_sid = true;
                last_meta_idx = if let Some(&cached) = session_indices.get(sid) {
                    cached
                } else {
                    let meta_idx = session_stmt
                        .query_row([sid], |r| {
                            Ok((
                                r.get::<_, Option<String>>(0)?,
                                r.get::<_, Option<String>>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        })
                        .optional()?
                        .map(|(repo, cwd, source)| {
                            let idx = session_metas.len();
                            session_metas.push(SessionFacetMeta::from_fields(
                                idx,
                                repo,
                                cwd.as_deref(),
                                &source,
                                repositories,
                                filters.source,
                            ));
                            idx
                        });
                    session_indices.insert(sid.to_owned(), meta_idx);
                    meta_idx
                };
            }
            let Some(meta_idx) = last_meta_idx else {
                continue;
            };
            let content_type = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
            let tool_name = match row.get_ref(2)? {
                ValueRef::Null => None,
                other => Some(other.as_str().map_err(rusqlite::Error::from)?),
            };
            acc.add_row(
                &session_metas[meta_idx],
                content_type,
                tool_name,
                1,
                filters,
            );
        }

        Ok(acc.finish())
    }
}
