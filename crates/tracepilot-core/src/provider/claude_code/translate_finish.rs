//! Finalization of translated Claude Code events into a [`ClaudeParse`].
//!
//! Separated from [`super::translate`] so input JSONL trees (`main` and
//! subagent [`super::reader::Line`] buffers) are dropped *before* allocating
//! [`TypedEventData`] structs. In compact mode, raw native records are dropped
//! immediately after harvesting [`NativeSummaryMeta`] and known non-incident
//! events move their fields out of `raw.data` without cloning.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::records::Rec;
use super::summary::NativeSummaryMeta;
use super::usage::CostSnapshot;
use super::{ClaudeCallUsage, ClaudeDiagnostics, ClaudeParse, NativePosition};
use crate::models::event_types::SessionEventType;
use crate::parsing::events::{
    RawEvent, TypedEvent, TypedEventData, retains_raw_data_in_compact, typed_data_from_owned_value,
    typed_data_from_raw,
};
use crate::provider::{NativeRecord, SessionSource};

pub(super) struct FinishedTranslation {
    pub(super) events: Vec<RawEvent>,
    pub(super) natives: Vec<Option<Arc<Value>>>,
    pub(super) positions: Vec<Option<NativePosition>>,
    pub(super) calls: Vec<ClaudeCallUsage>,
    pub(super) cost_snapshots: Vec<CostSnapshot>,
    pub(super) request_times: Vec<(usize, DateTime<Utc>)>,
    pub(super) diagnostics: ClaudeDiagnostics,
    pub(super) native_meta: NativeSummaryMeta,
}

impl FinishedTranslation {
    pub(super) fn build(self, compact: bool) -> ClaudeParse {
        let mut diagnostics = self.diagnostics;
        let mut natives = self.natives.into_iter();
        let events = self
            .events
            .into_iter()
            .map(|mut raw| {
                let record = natives.next().flatten();
                let event_type = SessionEventType::parse_wire(&raw.event_type);
                let (typed_data, warning) = if compact && !retains_raw_data_in_compact(&event_type)
                {
                    let data = std::mem::replace(&mut raw.data, Value::Null);
                    typed_data_from_owned_value(&event_type, data)
                } else {
                    typed_data_from_raw(&event_type, &raw.data)
                };
                if !compact {
                    raw.native = record.map(|record| NativeRecord {
                        source: SessionSource::ClaudeCode,
                        record_type: Rec(&record).native_type(),
                        data: Arc::unwrap_or_clone(record),
                    });
                }
                let counters = &mut diagnostics.events;
                counters.total_events += 1;
                if matches!(typed_data, TypedEventData::Other(_)) {
                    counters.fallback_events += 1;
                } else {
                    counters.typed_events += 1;
                }
                if let Some(warning) = &warning {
                    counters.record_warning(warning);
                }
                TypedEvent {
                    raw,
                    event_type,
                    typed_data,
                }
            })
            .collect();
        // The shared counter is every skipped line, so `has_warnings` sees them.
        diagnostics.events.malformed_lines =
            diagnostics.malformed_lines + diagnostics.oversized_lines;
        ClaudeParse {
            events,
            positions: self.positions,
            calls: self.calls,
            cost_snapshots: self.cost_snapshots,
            request_times: self.request_times,
            diagnostics,
            native_meta: self.native_meta,
        }
    }
}
