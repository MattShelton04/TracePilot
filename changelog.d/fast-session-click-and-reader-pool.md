### Changed

- Accelerate session switching and IPC queries via a bounded warm read-only SQLite reader pool, an in-memory `SessionLocator` cache, cached Copilot summaries and incident totals, zero-clone IPC-prepared `Arc<Vec<ConversationTurn>>` turn cache hits with single-flight reconstruction, compact `EventCache` storage, and zero-allocation event-type filtering.
