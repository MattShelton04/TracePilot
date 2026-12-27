### Changed

- Shrink `index.db` size and reduce SQLite write/WAL churn by dropping redundant indexes, making `idx_search_content_tool` partial, fixing `PRAGMA incremental_vacuum` to drain all reclaimed pages instead of stopping after 1 page, tuning SQLite read/write PRAGMAs, and batching FTS5 maintenance merges.
