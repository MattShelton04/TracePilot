### Changed
- Eliminated quadratic multi-batch FTS5 rebuilds, per-session trigger churn, duplicate `TurnReconstructor` allocations during search extraction, redundant child-row `DELETE`s on new sessions, and N+1 staleness queries during indexing.
