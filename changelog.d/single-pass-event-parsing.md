### Changed
- Reduced indexing latency and peak memory usage by deserializing Copilot event payloads directly into typed structures in a single pass and dropping redundant raw JSON trees during strict indexing of both Copilot and Claude Code sessions.
