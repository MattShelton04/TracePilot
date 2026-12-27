-- Per-session search facet counts, kept in lockstep with search_content.
-- Eliminates full scans of search_content for browse facets, unfiltered
-- counts, and search index statistics.
CREATE TABLE IF NOT EXISTS session_search_facets (
    session_id TEXT NOT NULL,
    content_type TEXT NOT NULL,
    tool_name TEXT NOT NULL DEFAULT '',
    row_count INTEGER NOT NULL,
    PRIMARY KEY (session_id, content_type, tool_name),
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
) WITHOUT ROWID;

INSERT INTO session_search_facets (session_id, content_type, tool_name, row_count)
SELECT session_id, content_type, COALESCE(tool_name, ''), COUNT(*)
FROM search_content
GROUP BY session_id, content_type, COALESCE(tool_name, '');

DROP TRIGGER IF EXISTS search_content_ai;
DROP TRIGGER IF EXISTS search_content_ad;
DROP TRIGGER IF EXISTS search_content_au;

CREATE TRIGGER search_content_ai AFTER INSERT ON search_content BEGIN
    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
    INSERT INTO session_search_facets(session_id, content_type, tool_name, row_count)
        VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), 1)
        ON CONFLICT(session_id, content_type, tool_name)
        DO UPDATE SET row_count = row_count + 1;
END;

CREATE TRIGGER search_content_ad AFTER DELETE ON search_content BEGIN
    INSERT INTO search_fts(search_fts, rowid, content) VALUES ('delete', old.id, old.content);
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

CREATE TRIGGER search_content_au AFTER UPDATE ON search_content BEGIN
    INSERT INTO search_fts(search_fts, rowid, content) VALUES ('delete', old.id, old.content);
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
END;
