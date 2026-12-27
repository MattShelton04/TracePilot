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
