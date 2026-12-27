### Changed
- Eliminate idle auto-refresh cache invalidation and redundant IPC traffic by emitting `{ changed: false }` on no-op incremental reindex passes, polling only active running sessions via `get_running_sessions`, coalescing post-index `list_sessions` calls, parallelizing Copilot liveness checks, and skipping redundant search facet fetches on pagination.
