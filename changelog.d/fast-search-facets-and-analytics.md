### Changed

- Accelerate search facets, browse counts, repository-filtered browsing, and analytics dashboard/code-impact queries via a `session_search_facets` rollup table, single-pass FTS facet aggregation, and fused SQL scans.
