DROP TRIGGER IF EXISTS search_content_ai;
DROP TRIGGER IF EXISTS search_content_ad;
DROP TRIGGER IF EXISTS search_content_au;

-- Reclaim redundant secondary-index storage and insert write amplification:
-- 1. `idx_session_incidents_type` has no reader (incidents are queried by session_id).
-- 2. `idx_search_content_session_event` duplicates the 36-byte session_id prefix
--    already indexed by `idx_search_content_session_ts_type`; `get_result_context`
--    serves a single session's rows in sub-millisecond time through the remaining index.
-- 3. `idx_search_content_tool` only needs non-NULL rows, cutting index size by ~35-50%
--    and skipping index updates for every non-tool message row.
DROP INDEX IF EXISTS idx_session_incidents_type;
DROP INDEX IF EXISTS idx_search_content_session_event;
DROP INDEX IF EXISTS idx_search_content_tool;
CREATE INDEX IF NOT EXISTS idx_search_content_tool
    ON search_content(tool_name)
    WHERE tool_name IS NOT NULL;

-- Per-session search facet counts, kept in lockstep with search_content.
-- Eliminates full scans of search_content for browse facets, unfiltered
-- counts, and search index statistics.
CREATE TABLE session_search_facets (
    session_id TEXT NOT NULL,
    content_type TEXT NOT NULL,
    tool_name TEXT NOT NULL DEFAULT '',
    has_tool INTEGER NOT NULL,
    row_count INTEGER NOT NULL,
    PRIMARY KEY (session_id, content_type, tool_name, has_tool),
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
) WITHOUT ROWID;

INSERT INTO session_search_facets (session_id, content_type, tool_name, has_tool, row_count)
SELECT session_id, content_type, COALESCE(tool_name, ''), tool_name IS NOT NULL, COUNT(*)
FROM search_content
GROUP BY session_id, content_type, tool_name;
