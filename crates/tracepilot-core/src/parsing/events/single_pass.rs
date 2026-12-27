//! Single-pass compact JSONL deserialization for Copilot events.
//!
//! Standard [`super::typed::parse_typed_events`] parses every line into a
//! `serde_json::Value` tree (`RawEvent.data`) and then deserializes that tree
//! a second time into [`TypedEventData`], keeping both copies resident.
//!
//! Indexing, turn reconstruction, pull-request extraction and search indexing
//! only read `typed_data` (plus raw `data` on the four rare incident kinds for
//! `session_incidents.detail_json`, and `TypedEventData::Other` for unknown
//! types). This module deserializes `data` directly from the JSON byte stream
//! into `TypedEventData` via [`serde::de::DeserializeSeed`], avoiding both the
//! intermediate `Value` DOM allocation and the second deserialization pass.

use std::fmt;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::de::{self, DeserializeSeed, MapAccess, Visitor};
use serde_json::Value;

use super::raw::{
    RawEvent, is_copilot_event, parse_json_line_lenient, recover_appended_record,
    visit_jsonl_raw_lines,
};
use super::typed::typed_data_from_raw;
use super::types::{ParsedEvents, TypedEvent, TypedEventData};
use crate::error::Result as CoreResult;
use crate::models::event_types::*;
use crate::parsing::diagnostics::{EventParseWarning, ParseDiagnostics};
use crate::provider::NativeRecord;

/// Dispatch a known [`SessionEventType`] to its `(TypedEventData variant, data struct)`.
macro_rules! dispatch_typed_event {
    ($et:expr, $f:ident, $fallback:expr) => {{
        use SessionEventType as E;
        match $et {
            E::SessionStart => $f!(SessionStart, SessionStartData),
            E::SessionShutdown => $f!(SessionShutdown, ShutdownData),
            E::UserMessage => $f!(UserMessage, UserMessageData),
            E::AssistantMessage => $f!(AssistantMessage, AssistantMessageData),
            E::AssistantTurnStart => $f!(TurnStart, TurnStartData),
            E::AssistantTurnEnd => $f!(TurnEnd, TurnEndData),
            E::ToolExecutionStart => $f!(ToolExecutionStart, ToolExecStartData),
            E::ToolExecutionComplete => $f!(ToolExecutionComplete, ToolExecCompleteData),
            E::SubagentStarted => $f!(SubagentStarted, SubagentStartedData),
            E::SubagentCompleted => $f!(SubagentCompleted, SubagentCompletedData),
            E::SubagentFailed => $f!(SubagentFailed, SubagentFailedData),
            E::SessionCompactionComplete => $f!(CompactionComplete, CompactionCompleteData),
            E::SessionCompactionStart => $f!(CompactionStart, CompactionStartData),
            E::SessionModelChange => $f!(ModelChange, ModelChangeData),
            E::SessionError => $f!(SessionError, SessionErrorData),
            E::SessionResume => $f!(SessionResume, SessionResumeData),
            E::SessionUsageCheckpoint => $f!(SessionUsageCheckpoint, UsageCheckpointData),
            E::SessionLimitsChanged => $f!(SessionLimitsChanged, SessionLimitsChangedData),
            E::SystemNotification => $f!(SystemNotification, SystemNotificationData),
            E::SkillInvoked => $f!(SkillInvoked, SkillInvokedData),
            E::PermissionRequested => $f!(PermissionRequested, PermissionRequestedData),
            E::PermissionCompleted => $f!(PermissionCompleted, PermissionCompletedData),
            E::ExternalToolRequested => $f!(ExternalToolRequested, ExternalToolRequestedData),
            E::Abort => $f!(Abort, AbortData),
            E::SessionPlanChanged => $f!(PlanChanged, PlanChangedData),
            E::SessionInfo => $f!(SessionInfo, SessionInfoData),
            E::SessionContextChanged => $f!(ContextChanged, SessionContext),
            E::SessionWorkspaceFileChanged => $f!(WorkspaceFileChanged, WorkspaceFileChangedData),
            E::ToolUserRequested => $f!(ToolUserRequested, ToolUserRequestedData),
            E::SessionTruncation => $f!(SessionTruncation, SessionTruncationData),
            E::AssistantReasoning => $f!(AssistantReasoning, AssistantReasoningData),
            E::SystemMessage => $f!(SystemMessage, SystemMessageData),
            E::SessionWarning => $f!(SessionWarning, SessionWarningData),
            E::SessionModeChanged => $f!(SessionModeChanged, SessionModeChangedData),
            E::SessionTaskComplete => $f!(SessionTaskComplete, SessionTaskCompleteData),
            E::SubagentSelected => $f!(SubagentSelected, SubagentSelectedData),
            E::SubagentDeselected => $f!(SubagentDeselected, SubagentDeselectedData),
            E::HookStart => $f!(HookStart, HookStartData),
            E::HookEnd => $f!(HookEnd, HookEndData),
            E::SessionHandoff => $f!(SessionHandoff, SessionHandoffData),
            E::SessionImportLegacy => $f!(SessionImportLegacy, SessionImportLegacyData),
            E::SessionRemoteSteerableChanged => {
                $f!(
                    SessionRemoteSteerableChanged,
                    SessionRemoteSteerableChangedData
                )
            }
            E::SessionScheduleCreated => $f!(SessionScheduleCreated, SessionScheduleCreatedData),
            E::SessionScheduleCancelled => {
                $f!(SessionScheduleCancelled, SessionScheduleCancelledData)
            }
            E::SessionScheduleRearmed => $f!(SessionScheduleRearmed, SessionScheduleRearmedData),
            E::SessionAutopilotObjectiveChanged => $f!(
                SessionAutopilotObjectiveChanged,
                SessionAutopilotObjectiveChangedData
            ),
            E::SessionModeNoticeDelivered => {
                $f!(SessionModeNoticeDelivered, SessionModeNoticeDeliveredData)
            }
            E::SessionPermissionsChanged => {
                $f!(SessionPermissionsChanged, SessionPermissionsChangedData)
            }
            E::SessionContextCleared => $f!(SessionContextCleared, SessionContextClearedData),
            E::SessionCompletionReceipt => {
                $f!(SessionCompletionReceipt, SessionCompletionReceiptData)
            }
            E::SessionFusionRouteFailed => {
                $f!(SessionFusionRouteFailed, SessionFusionRouteFailedData)
            }
            E::SessionFusionResolved => $f!(SessionFusionResolved, SessionFusionResolvedData),
            E::SessionFusionHandoff => $f!(SessionFusionHandoff, SessionFusionHandoffData),
            E::SessionFusionCommitStarted => {
                $f!(SessionFusionCommitStarted, SessionFusionCommitStartedData)
            }
            E::SessionFusionCompleted => $f!(SessionFusionCompleted, SessionFusionCompletedData),
            E::AssistantFusionPhaseCompleted => {
                $f!(
                    AssistantFusionPhaseCompleted,
                    AssistantFusionPhaseCompletedData
                )
            }
            E::AssistantFusionPhaseFailed => {
                $f!(AssistantFusionPhaseFailed, AssistantFusionPhaseFailedData)
            }
            E::ToolSearchActivated => $f!(ToolSearchActivated, ToolSearchActivatedData),
            E::SubagentConfigured => $f!(SubagentConfigured, SubagentConfiguredData),
            E::SessionBinaryAsset => $f!(SessionBinaryAsset, SessionBinaryAssetData),
            E::SessionAutoModeResolved => {
                $f!(SessionAutoModeResolved, SessionAutoModeResolvedData)
            }
            E::SessionCanvasRecorded => $f!(SessionCanvasRecorded, SessionCanvasRecordedData),
            E::SessionCanvasRemoved => $f!(SessionCanvasRemoved, SessionCanvasRemovedData),
            E::SessionModelDeselected => $f!(SessionModelDeselected, SessionModelDeselectedData),
            E::SessionFusionChangeCheckpoint => {
                $f!(
                    SessionFusionChangeCheckpoint,
                    SessionFusionChangeCheckpointData
                )
            }
            E::SessionPermissionRecovery => {
                $f!(SessionPermissionRecovery, SessionPermissionRecoveryData)
            }
            E::SkillInvokedRef => $f!(SkillInvokedRef, SkillInvokedRefData),
            E::SkillContextDelivered => $f!(SkillContextDelivered, SkillContextDeliveredData),
            E::SkillContextDeliveredRef => {
                $f!(SkillContextDeliveredRef, SkillContextDeliveredRefData)
            }
            E::PermissionCarriedForward => {
                $f!(PermissionCarriedForward, PermissionCarriedForwardData)
            }
            E::PermissionMessageAuthorization => {
                $f!(
                    PermissionMessageAuthorization,
                    PermissionMessageAuthorizationData
                )
            }
            E::PermissionMessageAuthorizationRead => {
                $f!(
                    PermissionMessageAuthorizationRead,
                    PermissionMessageAuthorizationReadData
                )
            }
            E::PermissionMessageAuthorizationDegraded => $f!(
                PermissionMessageAuthorizationDegraded,
                PermissionMessageAuthorizationDegradedData
            ),
            E::PermissionAssentDetected => {
                $f!(PermissionAssentDetected, PermissionAssentDetectedData)
            }
            E::PermissionContextualAuthorization => {
                $f!(
                    PermissionContextualAuthorization,
                    PermissionContextualAuthorizationData
                )
            }
            E::ModelCall => $f!(ModelCall, ModelCallData),
            E::Unknown(_) => $fallback,
        }
    }};
}

/// Parse `events.jsonl` directly into compact [`TypedEvent`]s without retaining
/// duplicate `raw.data` JSON trees on known non-incident events.
#[tracing::instrument(skip_all, fields(path = %path.display()))]
pub fn parse_typed_events_compact(path: &Path) -> CoreResult<ParsedEvents> {
    parse_typed_events_compact_cancellable(path, &|| false)
}

/// Compact single-pass parse with cancellation checkpoints.
pub fn parse_typed_events_compact_cancellable(
    path: &Path,
    is_cancelled: &impl Fn() -> bool,
) -> CoreResult<ParsedEvents> {
    let mut diagnostics = ParseDiagnostics::default();
    let mut events = Vec::new();
    let mut skill_contents = super::skill_refs::SkillContentResolver::default();
    let mut malformed = 0;

    let mut push_event = |mut event: TypedEvent, warning: Option<EventParseWarning>| {
        skill_contents.observe(&mut event.typed_data);
        diagnostics.total_events += 1;
        if matches!(event.typed_data, TypedEventData::Other(_)) {
            diagnostics.fallback_events += 1;
        } else {
            diagnostics.typed_events += 1;
        }
        if let Some(ref w) = warning {
            diagnostics.record_warning(w);
        }
        events.push(event);
    };

    visit_jsonl_raw_lines(path, is_cancelled, |line_number, bytes| {
        let parsed = match std::str::from_utf8(bytes).map(str::trim) {
            Ok("") => None,
            Ok(line) => Some(parse_compact_event_line(line).map_err(|e| e.to_string())),
            Err(error) => Some(Err(format!("not UTF-8: {error}"))),
        };
        match parsed {
            None => {}
            Some(Ok((event, warning))) => push_event(event, warning),
            Some(Err(error)) => {
                malformed += 1;
                match recover_appended_record(bytes, is_copilot_event) {
                    Some(raw) => {
                        tracing::warn!(line = line_number, error = %error, "Kept the event appended after a cut-off line");
                        let (event, warning) = compact_from_raw(raw);
                        push_event(event, warning);
                    }
                    None => {
                        tracing::warn!(line = line_number, error = %error, "Skipping malformed event line");
                    }
                }
            }
        }
    })?;

    diagnostics.malformed_lines = malformed;
    diagnostics.log_summary();
    Ok(ParsedEvents {
        events,
        diagnostics,
    })
}

/// Event kinds whose raw `data` JSON is persisted verbatim into
/// `session_incidents.detail_json` during indexing, plus `Unknown(_)` for
/// fallback/PR-link handling. These are rare (<0.1% of events), so keeping
/// their raw payload costs negligible memory while preserving exact output.
#[inline]
pub(crate) fn retains_raw_data_in_compact(event_type: &SessionEventType) -> bool {
    matches!(
        event_type,
        SessionEventType::SessionError
            | SessionEventType::SessionWarning
            | SessionEventType::SessionCompactionComplete
            | SessionEventType::SessionTruncation
            | SessionEventType::Unknown(_)
    )
}

fn compact_from_raw(mut raw: RawEvent) -> (TypedEvent, Option<EventParseWarning>) {
    let event_type = SessionEventType::parse_wire(raw.event_type.as_str());
    let (typed_data, warning) = typed_data_from_raw(&event_type, &raw.data);
    if !retains_raw_data_in_compact(&event_type) && !matches!(typed_data, TypedEventData::Other(_))
    {
        raw.data = Value::Null;
    }
    (
        TypedEvent {
            raw,
            event_type,
            typed_data,
        },
        warning,
    )
}

/// Zero-allocation peek for a trailing top-level `"type":"..."` field (e.g.
/// alphabetical JSON where `"data"` precedes `"type"`). Verified against the
/// actual `"type"` key inside `CompactEnvelopeVisitor`.
#[inline]
fn peek_trailing_event_type(line: &str) -> Option<SessionEventType> {
    let body = line.trim_end().strip_suffix('}')?.trim_end();
    let without_quote = body.strip_suffix('"')?;
    let quote_start = without_quote.rfind('"')?;
    let raw_val = &without_quote[quote_start + 1..];
    if raw_val.as_bytes().contains(&b'\\') {
        return None;
    }
    let before = without_quote[..quote_start]
        .trim_end()
        .strip_suffix(':')?
        .trim_end();
    before
        .ends_with("\"type\"")
        .then(|| SessionEventType::parse_wire(raw_val))
}

/// Deserialize one JSONL line directly into a compact [`TypedEvent`], falling
/// back to `parse_json_line_lenient` + `typed_data_from_raw` on schema drift,
/// escaped keys, or lone UTF-16 surrogates.
pub(super) fn parse_compact_event_line(
    line: &str,
) -> serde_json::Result<(TypedEvent, Option<EventParseWarning>)> {
    let hint = peek_trailing_event_type(line);
    let mut de = serde_json::Deserializer::from_str(line);
    if let Ok(event) = CompactEnvelopeSeed(hint).deserialize(&mut de)
        && de.end().is_ok()
    {
        return Ok((event.event, event.warning));
    }
    Ok(compact_from_raw(parse_json_line_lenient(line)?))
}

/// Deserialize an owned `Value` into [`TypedEventData`] without cloning strings
/// or collections.
pub(crate) fn typed_data_from_owned_value(
    event_type: &SessionEventType,
    data: Value,
) -> (TypedEventData, Option<EventParseWarning>) {
    macro_rules! from_val {
        ($variant:ident, $ty:ty) => {{
            match serde_json::from_value::<$ty>(data) {
                Ok(typed) => (TypedEventData::$variant(typed), None),
                Err(e) => (
                    TypedEventData::Other(Value::Null),
                    Some(EventParseWarning::DeserializationFailed {
                        event_type: event_type.to_string(),
                        error: e.to_string(),
                    }),
                ),
            }
        }};
    }

    dispatch_typed_event!(event_type, from_val, {
        let name = event_type.to_string();
        (
            TypedEventData::Other(data),
            Some(EventParseWarning::UnknownEventType { event_type: name }),
        )
    })
}

struct CompactEnvelope {
    event: TypedEvent,
    warning: Option<EventParseWarning>,
}

struct CompactEnvelopeSeed(Option<SessionEventType>);

impl<'de> DeserializeSeed<'de> for CompactEnvelopeSeed {
    type Value = CompactEnvelope;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(CompactEnvelopeVisitor { hint: self.0 })
    }
}

struct CompactEnvelopeVisitor {
    hint: Option<SessionEventType>,
}

impl<'de> Visitor<'de> for CompactEnvelopeVisitor {
    type Value = CompactEnvelope;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a Copilot JSONL event object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut raw_type: Option<String> = None;
        let mut parsed_type: Option<SessionEventType> = None;
        let mut used_hint = false;
        let mut id: Option<String> = None;
        let mut timestamp: Option<DateTime<Utc>> = None;
        let mut parent_id: Option<String> = None;
        let mut agent_id: Option<String> = None;
        let mut native: Option<NativeRecord> = None;
        let mut typed_data: Option<TypedEventData> = None;
        let mut raw_data: Option<Value> = None;
        let mut saw_data = false;

        while let Some(key) = map.next_key::<&str>()? {
            match key {
                "type" => {
                    let s: String = map.next_value()?;
                    let et = SessionEventType::parse_wire(&s);
                    if used_hint && self.hint.as_ref() != Some(&et) {
                        return Err(de::Error::custom("event type hint mismatch"));
                    }
                    parsed_type = Some(et);
                    raw_type = Some(s);
                }
                "id" => id = map.next_value()?,
                "timestamp" => timestamp = map.next_value()?,
                "parentId" => parent_id = map.next_value()?,
                "agentId" => agent_id = map.next_value()?,
                "native" => native = map.next_value()?,
                "data" => {
                    saw_data = true;
                    let target = match parsed_type.as_ref() {
                        Some(et) => Some(et),
                        None => {
                            if let Some(et) = self.hint.as_ref() {
                                used_hint = true;
                                Some(et)
                            } else {
                                None
                            }
                        }
                    };
                    match target {
                        Some(et) if !retains_raw_data_in_compact(et) => {
                            typed_data = Some(map.next_value_seed(TypedDataSeed(et))?);
                        }
                        _ => {
                            raw_data = Some(map.next_value()?);
                        }
                    }
                }
                _ => {
                    let _ = map.next_value::<de::IgnoredAny>()?;
                }
            }
        }

        let raw_type = raw_type.ok_or_else(|| de::Error::missing_field("type"))?;
        if !saw_data {
            return Err(de::Error::missing_field("data"));
        }
        let event_type = parsed_type.unwrap_or_else(|| SessionEventType::parse_wire(&raw_type));

        let (typed_data, warning, data_value) = match (typed_data, raw_data) {
            (Some(td), None) => (td, None, Value::Null),
            (None, Some(val)) => {
                if retains_raw_data_in_compact(&event_type) {
                    let (td, warn) = typed_data_from_raw(&event_type, &val);
                    (td, warn, val)
                } else {
                    let (td, warn) = typed_data_from_owned_value(&event_type, val);
                    if warn.is_some() {
                        // Fall back to RawEvent path so `TypedEventData::Other`
                        // preserves the original JSON payload verbatim.
                        return Err(de::Error::custom("schema mismatch fallback"));
                    }
                    (td, None, Value::Null)
                }
            }
            _ => return Err(de::Error::missing_field("data")),
        };

        Ok(CompactEnvelope {
            event: TypedEvent {
                raw: RawEvent {
                    event_type: raw_type,
                    data: data_value,
                    id,
                    timestamp,
                    parent_id,
                    agent_id,
                    native,
                },
                event_type,
                typed_data,
            },
            warning,
        })
    }
}

struct TypedDataSeed<'a>(&'a SessionEventType);

impl<'de> DeserializeSeed<'de> for TypedDataSeed<'_> {
    type Value = TypedEventData;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        macro_rules! direct {
            ($variant:ident, $ty:ty) => {
                <$ty as de::Deserialize>::deserialize(deserializer).map(TypedEventData::$variant)
            };
        }

        dispatch_typed_event!(self.0, direct, Err(de::Error::custom("requires raw data")))
    }
}
