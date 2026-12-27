//! `IndexDb` search and facet query methods that execute against the FTS index.

use rusqlite::params_from_iter;

use super::query_builder::SearchQueryBuilder;
use super::sanitize::{map_search_result, sanitize_fts_query};
use super::{SearchFacets, SearchFilters, SearchResult};
use crate::Result;
use crate::index_db::IndexDb;
use crate::index_db::helpers::RepositoryScope;

/// How a query reads once sanitized for FTS5.
enum QueryMatch {
    /// No query: browse every row the filters allow.
    Browse,
    /// An FTS5 MATCH expression.
    Fts(String),
    /// Text with no searchable terms (`*`, `!!!`, a bare `NOT`). It matches
    /// nothing rather than falling back to browsing the whole index.
    Nothing,
}

impl QueryMatch {
    fn of(query: Option<&str>) -> Self {
        match query.filter(|q| !q.trim().is_empty()) {
            None => Self::Browse,
            Some(q) => match sanitize_fts_query(q) {
                s if s.is_empty() => Self::Nothing,
                s => Self::Fts(s),
            },
        }
    }

    fn fts(&self) -> Option<&str> {
        match self {
            Self::Fts(s) => Some(s),
            _ => None,
        }
    }
}

enum FacetDimension {
    ContentType,
    Repository,
    ToolName,
}

impl IndexDb {
    // ── Unified query methods ───────────────────────────────────────

    /// Query content with optional FTS. A blank or absent `query` browses; a
    /// query uses FTS MATCH, and one with no searchable terms matches nothing.
    pub fn query_content(
        &self,
        query: Option<&str>,
        filters: &SearchFilters,
    ) -> Result<Vec<SearchResult>> {
        let query = QueryMatch::of(query);
        if matches!(query, QueryMatch::Nothing) {
            return Ok(Vec::new());
        }
        let sanitized = query.fts();
        let is_fts = sanitized.is_some();

        let snippet_col = if is_fts {
            "snippet(search_fts, 0, '\x01MARK_OPEN\x01', '\x01MARK_CLOSE\x01', '…', 48)"
        } else {
            // Measure a prefix so browsing never reads a whole long row.
            "CASE WHEN LENGTH(SUBSTR(sc.content, 1, 201)) > 200 \
                  THEN SUBSTR(sc.content, 1, 200) || '…' \
                  ELSE sc.content END"
        };

        let base_select = format!(
            "SELECT sc.id, sc.session_id, sc.content_type, sc.turn_number, sc.event_index, \
                    sc.timestamp_unix, sc.tool_name, {snippet_col}, sc.metadata_json, \
                    s.summary, s.repository, s.branch, s.updated_at, s.source"
        );

        let repositories = self.repository_scope(filters)?;
        let limit = filters.limit.unwrap_or(50).min(200);
        let offset = filters.offset.unwrap_or(0);

        // Browse filtered by repository without tool_name: drive from matching
        // sessions through covering index idx_search_content_session_ts_type to
        // pick top-N ids without reading search_content heap rows before sorting.
        if !is_fts
            && let Some(scope) = repositories.as_ref()
            && filters.session_id.is_none()
            && filters.tool_names.is_empty()
            && self.has_named_index("idx_search_content_session_ts_type")
        {
            return self.query_content_repo_covering(snippet_col, filters, scope, limit, offset);
        }

        let mut builder = SearchQueryBuilder::new(&base_select, is_fts);
        if !is_fts && repositories.is_none() && filters.session_id.is_none() {
            builder = builder.with_content_first_join();
        }
        let (sql, params) = builder
            .with_optional_fts_match(sanitized)
            .with_filters(filters, repositories.as_ref())
            .with_sort(filters.sort_by.as_deref())
            .with_pagination(limit, offset)
            .build();

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params_from_iter(params.iter().map(|p| p.as_ref())),
            map_search_result,
        )?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// Count matching rows with optional FTS.
    pub fn query_count(&self, query: Option<&str>, filters: &SearchFilters) -> Result<i64> {
        let query = QueryMatch::of(query);
        if matches!(query, QueryMatch::Nothing) {
            return Ok(0);
        }
        let sanitized = query.fts();
        let is_fts = sanitized.is_some();

        let repositories = self.repository_scope(filters)?;

        // Unfiltered FTS count: search_fts is content-synced 1:1 with
        // search_content, so counting search_fts directly avoids 300k PK lookups.
        if let Some(fts_query) = sanitized
            && filters.content_types.is_empty()
            && filters.exclude_content_types.is_empty()
            && repositories.is_none()
            && filters.tool_names.is_empty()
            && filters.session_id.is_none()
            && filters.source.is_none()
            && filters.date_from_unix.is_none()
            && filters.date_to_unix.is_none()
        {
            let count: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM search_fts WHERE search_fts MATCH ?1",
                [fts_query],
                |row| row.get(0),
            )?;
            return Ok(count);
        }

        if !is_fts && self.can_use_facet_rollup(filters) {
            return self.query_count_from_facets(filters, repositories.as_ref());
        }

        let (sql, params) = SearchQueryBuilder::content_aggregate("SELECT COUNT(*)", is_fts)
            .with_optional_fts_match(sanitized)
            .with_filters(filters, repositories.as_ref())
            .build();

        let count: i64 = self.conn.query_row(
            &sql,
            params_from_iter(params.iter().map(|p| p.as_ref())),
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Get facet counts with optional FTS.
    /// Each facet dimension excludes its own filter for proper faceted navigation.
    pub fn facets(&self, query: Option<&str>, filters: &SearchFilters) -> Result<SearchFacets> {
        let query = QueryMatch::of(query);
        if matches!(query, QueryMatch::Nothing) {
            return Ok(SearchFacets {
                by_content_type: Vec::new(),
                by_repository: Vec::new(),
                by_tool_name: Vec::new(),
                total_matches: 0,
                session_count: 0,
            });
        }
        let sanitized = query.fts();
        let repositories = self.repository_scope(filters)?;
        let repositories = repositories.as_ref();

        if let Some(fts_query) = sanitized {
            return self.fts_facets_single_pass(fts_query, filters, repositories);
        }
        if self.can_use_facet_rollup(filters) {
            return self.browse_facets_from_rollup(filters, repositories);
        }

        let by_content_type = {
            let excl = SearchFilters {
                content_types: Vec::new(),
                ..filters.clone()
            };
            self.facet_dimension(FacetDimension::ContentType, sanitized, &excl, repositories)?
        };

        let by_repository = {
            let excl = SearchFilters {
                repositories: Vec::new(),
                ..filters.clone()
            };
            self.facet_dimension(FacetDimension::Repository, sanitized, &excl, None)?
        };

        let by_tool_name = {
            let excl = SearchFilters {
                tool_names: Vec::new(),
                ..filters.clone()
            };
            self.facet_dimension(FacetDimension::ToolName, sanitized, &excl, repositories)?
        };

        // Total matches and distinct sessions
        let (total_matches, session_count) = self.totals_query(sanitized, filters, repositories)?;

        Ok(SearchFacets {
            by_content_type,
            by_repository,
            by_tool_name,
            total_matches,
            session_count,
        })
    }

    // ── Private helpers ─────────────────────────────────────────────

    /// The repository filter as the session list applies it. A plain value
    /// that names no repository selects the folder of that name, so a typed
    /// `repo:<folder>` finds folder-only sessions.
    fn repository_scope(&self, filters: &SearchFilters) -> Result<Option<RepositoryScope>> {
        RepositoryScope::resolve(&self.conn, &filters.repositories, true)
    }

    /// Run a single facet-dimension query (content_type, repository, or tool_name).
    fn facet_dimension(
        &self,
        dimension: FacetDimension,
        sanitized_query: Option<&str>,
        filters: &SearchFilters,
        repositories: Option<&RepositoryScope>,
    ) -> Result<Vec<(String, i64)>> {
        let is_fts = sanitized_query.is_some();
        let (column, extra_where, limit) = match dimension {
            FacetDimension::ContentType => ("sc.content_type", None, None),
            FacetDimension::Repository => {
                ("s.repository", Some("s.repository IS NOT NULL"), Some(20))
            }
            FacetDimension::ToolName => {
                ("sc.tool_name", Some("sc.tool_name IS NOT NULL"), Some(20))
            }
        };
        let base_select = format!("SELECT {column}, COUNT(*)");

        let mut builder = match dimension {
            FacetDimension::Repository => SearchQueryBuilder::new(&base_select, is_fts),
            _ => SearchQueryBuilder::content_aggregate(&base_select, is_fts),
        }
        .with_optional_fts_match(sanitized_query);

        if let Some(extra) = extra_where {
            builder = builder.with_extra_where(extra);
        }

        let order_by = format!("ORDER BY COUNT(*) DESC, {column} ASC");
        builder = builder
            .with_filters(filters, repositories)
            .with_group_by(column, Some(&order_by));

        if let Some(n) = limit {
            builder = builder.with_limit(n);
        }

        let (sql, params) = builder.build();

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.iter().map(|p| p.as_ref())), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// Run the totals sub-query (COUNT + COUNT DISTINCT session_id).
    fn totals_query(
        &self,
        sanitized_query: Option<&str>,
        filters: &SearchFilters,
        repositories: Option<&RepositoryScope>,
    ) -> Result<(i64, i64)> {
        let is_fts = sanitized_query.is_some();

        let (sql, params) = SearchQueryBuilder::content_aggregate(
            "SELECT COUNT(*), COUNT(DISTINCT sc.session_id)",
            is_fts,
        )
        .with_optional_fts_match(sanitized_query)
        .with_filters(filters, repositories)
        .build();

        Ok(self.conn.query_row(
            &sql,
            params_from_iter(params.iter().map(|p| p.as_ref())),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// Deferred covering-index browse query when filtering by repository:
    /// picks top-N ids via `idx_search_content_session_ts_type` before reading
    /// `search_content` heap pages for the final page.
    fn query_content_repo_covering(
        &self,
        snippet_col: &str,
        filters: &SearchFilters,
        repositories: &RepositoryScope,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<SearchResult>> {
        use rusqlite::types::ToSql;
        use tracepilot_core::utils::sqlite::build_in_placeholders;

        let dir = if filters.sort_by.as_deref() == Some("oldest") {
            "ASC"
        } else {
            "DESC"
        };
        let (repo_cond, repo_vals) = repositories.condition();
        let mut clauses: Vec<String> = vec![repo_cond];
        let mut params: Vec<Box<dyn ToSql>> = repo_vals
            .into_iter()
            .map(|v| Box::new(v) as Box<dyn ToSql>)
            .collect();

        if let Some(source) = filters.source {
            clauses.push("s.source = ?".to_string());
            params.push(Box::new(source.as_str()));
        }
        if !filters.content_types.is_empty() {
            clauses.push(format!(
                "sc.content_type IN ({})",
                build_in_placeholders(filters.content_types.len())
            ));
            for ct in &filters.content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if !filters.exclude_content_types.is_empty() {
            clauses.push(format!(
                "sc.content_type NOT IN ({})",
                build_in_placeholders(filters.exclude_content_types.len())
            ));
            for ct in &filters.exclude_content_types {
                params.push(Box::new(ct.clone()));
            }
        }
        if let Some(from_unix) = filters.date_from_unix {
            clauses.push("sc.timestamp_unix >= ?".to_string());
            params.push(Box::new(from_unix));
        }
        if let Some(to_unix) = filters.date_to_unix {
            clauses.push("sc.timestamp_unix <= ?".to_string());
            params.push(Box::new(to_unix));
        }

        params.push(Box::new(limit as i64));
        params.push(Box::new(offset as i64));

        let sql = format!(
            "WITH top_ids AS ( \
                SELECT sc.id, sc.timestamp_unix \
                FROM sessions s \
                CROSS JOIN search_content sc INDEXED BY idx_search_content_session_ts_type \
                    ON sc.session_id = s.id \
                WHERE {} \
                ORDER BY sc.timestamp_unix {dir} NULLS LAST \
                LIMIT ? OFFSET ? \
             ) \
             SELECT sc.id, sc.session_id, sc.content_type, sc.turn_number, sc.event_index, \
                    sc.timestamp_unix, sc.tool_name, {snippet_col}, sc.metadata_json, \
                    s.summary, s.repository, s.branch, s.updated_at, s.source \
             FROM top_ids t \
             JOIN search_content sc ON sc.id = t.id \
             JOIN sessions s ON s.id = sc.session_id \
             ORDER BY t.timestamp_unix {dir} NULLS LAST",
            clauses.join(" AND ")
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params_from_iter(params.iter().map(|p| p.as_ref())),
            map_search_result,
        )?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// Get content type facet counts (without a search query).
    pub fn query_content_type_facets(&self) -> Result<Vec<(String, i64)>> {
        let sql = if self.has_search_facets_table() {
            "SELECT content_type, SUM(row_count) FROM session_search_facets \
             GROUP BY content_type ORDER BY SUM(row_count) DESC, content_type ASC"
        } else {
            "SELECT content_type, COUNT(*) FROM search_content GROUP BY content_type ORDER BY COUNT(*) DESC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// Get repository facet counts (without a search query).
    pub fn query_repository_facets(&self) -> Result<Vec<(String, i64)>> {
        let sql = if self.has_search_facets_table() {
            "SELECT s.repository, SUM(f.row_count) FROM session_search_facets f \
             JOIN sessions s ON s.id = f.session_id \
             WHERE s.repository IS NOT NULL \
             GROUP BY s.repository ORDER BY SUM(f.row_count) DESC, s.repository ASC LIMIT 20"
        } else {
            "SELECT s.repository, COUNT(*) FROM search_content sc \
             JOIN sessions s ON s.id = sc.session_id \
             WHERE s.repository IS NOT NULL \
             GROUP BY s.repository ORDER BY COUNT(*) DESC LIMIT 20"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// Get tool name facet counts (without a search query).
    pub fn query_tool_name_facets(&self) -> Result<Vec<(String, i64)>> {
        let sql = if self.has_search_facets_table() {
            "SELECT tool_name, SUM(row_count) FROM session_search_facets \
             WHERE tool_name != '' \
             GROUP BY tool_name ORDER BY SUM(row_count) DESC, tool_name ASC LIMIT 20"
        } else {
            "SELECT tool_name, COUNT(*) FROM search_content \
             WHERE tool_name IS NOT NULL \
             GROUP BY tool_name ORDER BY COUNT(*) DESC LIMIT 20"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }
}
