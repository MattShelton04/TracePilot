CREATE TRIGGER IF NOT EXISTS search_content_ai AFTER INSERT ON search_content BEGIN
    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
    INSERT INTO session_search_facets(session_id, content_type, tool_name, has_tool, row_count)
        VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), new.tool_name IS NOT NULL, 1)
        ON CONFLICT(session_id, content_type, tool_name, has_tool)
        DO UPDATE SET row_count = row_count + 1;
END;

CREATE TRIGGER IF NOT EXISTS search_content_ad AFTER DELETE ON search_content BEGIN
    INSERT INTO search_fts(search_fts, rowid, content) VALUES ('delete', old.id, old.content);
    UPDATE session_search_facets
        SET row_count = row_count - 1
        WHERE session_id = old.session_id
          AND content_type = old.content_type
          AND has_tool = (old.tool_name IS NOT NULL)
          AND tool_name = COALESCE(old.tool_name, '');
    DELETE FROM session_search_facets
        WHERE session_id = old.session_id
          AND content_type = old.content_type
          AND has_tool = (old.tool_name IS NOT NULL)
          AND tool_name = COALESCE(old.tool_name, '')
          AND row_count <= 0;
END;

CREATE TRIGGER IF NOT EXISTS search_content_au AFTER UPDATE ON search_content BEGIN
    INSERT INTO search_fts(search_fts, rowid, content) VALUES ('delete', old.id, old.content);
    INSERT INTO search_fts(rowid, content) VALUES (new.id, new.content);
    UPDATE session_search_facets
        SET row_count = row_count - 1
        WHERE session_id = old.session_id
          AND content_type = old.content_type
          AND has_tool = (old.tool_name IS NOT NULL)
          AND tool_name = COALESCE(old.tool_name, '');
    DELETE FROM session_search_facets
        WHERE session_id = old.session_id
          AND content_type = old.content_type
          AND has_tool = (old.tool_name IS NOT NULL)
          AND tool_name = COALESCE(old.tool_name, '')
          AND row_count <= 0;
    INSERT INTO session_search_facets(session_id, content_type, tool_name, has_tool, row_count)
        VALUES (new.session_id, new.content_type, COALESCE(new.tool_name, ''), new.tool_name IS NOT NULL, 1)
        ON CONFLICT(session_id, content_type, tool_name, has_tool)
        DO UPDATE SET row_count = row_count + 1;
END;
