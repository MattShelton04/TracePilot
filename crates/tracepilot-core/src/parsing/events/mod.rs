//! Parser for `events.jsonl` — the line-delimited JSON event log.
//!
//! ## Pipeline
//!
//! ```text
//! events.jsonl
//!   → parse_events_jsonl()  → Vec<RawEvent>  (skip malformed lines)
//!   → parse_typed_events()  → ParsedEvents { events: Vec<TypedEvent>, diagnostics }
//! ```
//!
//! Each line is a JSON object with at minimum: `{ type, data, id, timestamp }`.
//! Envelope `parentId` links event order. `agentId` and payload parent IDs identify ownership.
//!
//! Unknown event types and deserialization failures are tracked in
//! [`ParseDiagnostics`](crate::parsing::diagnostics::ParseDiagnostics) rather than being
//! silently swallowed, enabling debugging and parse-quality reporting.
//!
//! ## Submodules
//!
//! - [`raw`] — [`RawEvent`] envelope and line-oriented JSONL parsing.
//! - [`typed`] — [`TypedEvent`]/[`TypedEventData`] enums and typed deserialization.
//! - [`aggregate`] — Session-level extraction helpers (shutdown merge, session start).
//! - [`session_model`] — The model the session is on, followed through its events.

mod aggregate;
mod raw;
mod session_model;
mod single_pass;
mod skill_refs;
mod snapshot;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod tests;
mod typed;
mod typed_extended;
mod types;

pub use aggregate::{extract_combined_shutdown_data, extract_session_start};
pub use raw::{RawEvent, events_to_jsonl};
pub use session_model::{
    AUTO_MODEL, SessionEffortTracker, SessionModelTracker, current_session_effort,
    current_session_model, is_auto_model,
};
pub use single_pass::{parse_typed_events_compact, parse_typed_events_compact_cancellable};
pub use snapshot::{EventSnapshot, load_event_snapshot};
pub use typed::{
    ParsedEvents, TypedEvent, TypedEventData, parse_typed_events, parse_typed_events_cancellable,
    parse_typed_events_if_exists,
};

pub(crate) use raw::{parse_json_line_lenient, recover_appended_record};
pub(crate) use single_pass::{retains_raw_data_in_compact, typed_data_from_owned_value};
pub(crate) use typed::typed_data_from_raw;
mod agent_usage;
pub use agent_usage::extract_agent_usage;
