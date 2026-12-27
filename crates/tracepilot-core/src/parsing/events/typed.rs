//! Typed event deserialization — turns [`RawEvent`] envelopes into [`TypedEvent`]s.

use super::raw::visit_events_jsonl;
use crate::error::Result;
use crate::models::event_types::SessionEventType;
use crate::parsing::diagnostics::{EventParseWarning, ParseDiagnostics};
use serde::de::{self, DeserializeSeed};
use serde_json::Value;
use std::path::Path;

pub use super::types::{ParsedEvents, TypedEvent, TypedEventData};

/// Deserialize the `data` field of a [`RawEvent`] into the appropriate typed variant.
///
/// Returns `(typed_data, optional_warning)`. On success, the warning is `None`.
/// On failure (unknown type or deserialization error), the raw JSON `Value` is
/// preserved as [`TypedEventData::Other`] and a warning is returned.
///
/// The `ContextChanged` variant wraps `SessionContext` — the same struct used
/// by `session.start` and `session.resume`.
pub(crate) fn typed_data_from_raw(
    event_type: &SessionEventType,
    data: &Value,
) -> (TypedEventData, Option<EventParseWarning>) {
    if let SessionEventType::Unknown(name) = event_type {
        return (
            TypedEventData::Other(data.clone()),
            Some(EventParseWarning::UnknownEventType {
                event_type: name.clone(),
            }),
        );
    }
    match TypedDataSeed(event_type).deserialize(data) {
        Ok(typed) => (typed, None),
        Err(e) => (
            TypedEventData::Other(data.clone()),
            Some(EventParseWarning::DeserializationFailed {
                event_type: event_type.to_string(),
                error: e.to_string(),
            }),
        ),
    }
}

/// One exhaustive dispatch table for both raw Values and streaming JSON.
/// Each variant constructor determines its payload type.
pub(super) struct TypedDataSeed<'a>(pub(super) &'a SessionEventType);

impl<'de> DeserializeSeed<'de> for TypedDataSeed<'_> {
    type Value = TypedEventData;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<Self::Value, D::Error> {
        use SessionEventType as E;
        match self.0 {
            E::SessionStart => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionStart)
            }
            E::SessionShutdown => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionShutdown)
            }
            E::UserMessage => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::UserMessage)
            }
            E::AssistantMessage => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::AssistantMessage)
            }
            E::AssistantTurnStart => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::TurnStart)
            }
            E::AssistantTurnEnd => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::TurnEnd)
            }
            E::ToolExecutionStart => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::ToolExecutionStart),
            E::ToolExecutionComplete => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::ToolExecutionComplete),
            E::SubagentStarted => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SubagentStarted)
            }
            E::SubagentCompleted => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SubagentCompleted)
            }
            E::SubagentFailed => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SubagentFailed)
            }
            E::SessionCompactionComplete => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::CompactionComplete),
            E::SessionCompactionStart => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::CompactionStart)
            }
            E::SessionModelChange => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::ModelChange)
            }
            E::SessionError => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionError)
            }
            E::SessionResume => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionResume)
            }
            E::SessionUsageCheckpoint => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionUsageCheckpoint),
            E::SessionLimitsChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionLimitsChanged),
            E::SystemNotification => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SystemNotification),
            E::SkillInvoked => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SkillInvoked)
            }
            E::PermissionRequested => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionRequested),
            E::PermissionCompleted => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionCompleted),
            E::ExternalToolRequested => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::ExternalToolRequested),
            E::Abort => serde::Deserialize::deserialize(deserializer).map(TypedEventData::Abort),
            E::SessionPlanChanged => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::PlanChanged)
            }
            E::SessionInfo => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionInfo)
            }
            E::SessionContextChanged => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::ContextChanged)
            }
            E::SessionWorkspaceFileChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::WorkspaceFileChanged),
            E::ToolUserRequested => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::ToolUserRequested)
            }
            E::SessionTruncation => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionTruncation)
            }
            E::AssistantReasoning => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::AssistantReasoning),
            E::SystemMessage => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SystemMessage)
            }
            E::SessionWarning => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionWarning)
            }
            E::SessionModeChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionModeChanged),
            E::SessionTaskComplete => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionTaskComplete),
            E::SubagentSelected => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SubagentSelected)
            }
            E::SubagentDeselected => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SubagentDeselected),
            E::HookStart => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::HookStart)
            }
            E::HookEnd => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::HookEnd)
            }
            E::SessionHandoff => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SessionHandoff)
            }
            E::SessionImportLegacy => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionImportLegacy),
            E::SessionRemoteSteerableChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionRemoteSteerableChanged),
            E::SessionScheduleCreated => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionScheduleCreated),
            E::SessionScheduleCancelled => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionScheduleCancelled),
            E::SessionScheduleRearmed => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionScheduleRearmed),
            E::SessionAutopilotObjectiveChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionAutopilotObjectiveChanged),
            E::SessionModeNoticeDelivered => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionModeNoticeDelivered),
            E::SessionPermissionsChanged => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionPermissionsChanged),
            E::SessionContextCleared => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionContextCleared),
            E::SessionCompletionReceipt => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionCompletionReceipt),
            E::SessionFusionRouteFailed => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionRouteFailed),
            E::SessionFusionResolved => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionResolved),
            E::SessionFusionHandoff => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionHandoff),
            E::SessionFusionCommitStarted => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionCommitStarted),
            E::SessionFusionCompleted => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionCompleted),
            E::AssistantFusionPhaseCompleted => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::AssistantFusionPhaseCompleted),
            E::AssistantFusionPhaseFailed => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::AssistantFusionPhaseFailed),
            E::ToolSearchActivated => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::ToolSearchActivated),
            E::SubagentConfigured => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SubagentConfigured),
            E::SessionBinaryAsset => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionBinaryAsset),
            E::SessionAutoModeResolved => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionAutoModeResolved),
            E::SessionCanvasRecorded => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionCanvasRecorded),
            E::SessionCanvasRemoved => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionCanvasRemoved),
            E::SessionModelDeselected => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionModelDeselected),
            E::SessionFusionChangeCheckpoint => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionFusionChangeCheckpoint),
            E::SessionPermissionRecovery => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SessionPermissionRecovery),
            E::SkillInvokedRef => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::SkillInvokedRef)
            }
            E::SkillContextDelivered => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SkillContextDelivered),
            E::SkillContextDeliveredRef => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::SkillContextDeliveredRef),
            E::PermissionCarriedForward => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionCarriedForward),
            E::PermissionMessageAuthorization => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionMessageAuthorization),
            E::PermissionMessageAuthorizationRead => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionMessageAuthorizationRead),
            E::PermissionMessageAuthorizationDegraded => {
                serde::Deserialize::deserialize(deserializer)
                    .map(TypedEventData::PermissionMessageAuthorizationDegraded)
            }
            E::PermissionAssentDetected => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionAssentDetected),
            E::PermissionContextualAuthorization => serde::Deserialize::deserialize(deserializer)
                .map(TypedEventData::PermissionContextualAuthorization),
            E::ModelCall => {
                serde::Deserialize::deserialize(deserializer).map(TypedEventData::ModelCall)
            }
            E::Unknown(_) => Err(de::Error::custom("unknown event type")),
        }
    }
}

/// Parse `events.jsonl` into fully typed events with diagnostics.
///
/// Reads the file line-by-line, parses each [`RawEvent`], converts the string
/// event type into [`SessionEventType`], and deserializes data into the matching
/// typed struct — falling back to [`TypedEventData::Other`] on failure.
///
/// Returns [`ParsedEvents`] containing both the events and parsing diagnostics
/// (unknown event types, deserialization failures, malformed line counts).
#[tracing::instrument(skip_all, fields(path = %path.display()))]
pub fn parse_typed_events(path: &Path) -> Result<ParsedEvents> {
    parse_typed_events_cancellable(path, &|| false)
}

/// Parse with cancellation checkpoints during buffered reads and conversion.
pub fn parse_typed_events_cancellable(
    path: &Path,
    is_cancelled: &impl Fn() -> bool,
) -> Result<ParsedEvents> {
    let mut diagnostics = ParseDiagnostics::default();
    let mut events = Vec::new();
    let mut skill_contents = super::skill_refs::SkillContentResolver::default();
    let malformed = visit_events_jsonl(path, is_cancelled, |raw| {
        let event_type = SessionEventType::parse_wire(raw.event_type.as_str());
        let (mut typed_data, warning) = typed_data_from_raw(&event_type, &raw.data);
        skill_contents.observe(&mut typed_data);

        diagnostics.total_events += 1;
        if matches!(typed_data, TypedEventData::Other(_)) {
            diagnostics.fallback_events += 1;
        } else {
            diagnostics.typed_events += 1;
        }
        if let Some(ref w) = warning {
            diagnostics.record_warning(w);
        }

        events.push(TypedEvent {
            raw,
            event_type,
            typed_data,
        });
    })?;

    diagnostics.malformed_lines = malformed;
    diagnostics.log_summary();
    Ok(ParsedEvents {
        events,
        diagnostics,
    })
}

/// Parse `events.jsonl` if it exists, returning `Ok(None)` if it does not.
///
/// Many session directories exist on disk (with `workspace.yaml`, `checkpoints/`,
/// `files/`, …) without an `events.jsonl` — e.g. freshly-created sessions, or
/// sessions whose event log was cleaned up. Callers in best-effort contexts
/// (prefetch, shutdown metrics, attribution scans) should treat that as "no
/// events" rather than a hard error. Other I/O errors (permission denied,
/// not-a-file, …) are still surfaced.
#[tracing::instrument(skip_all, fields(path = %path.display()))]
pub fn parse_typed_events_if_exists(path: &Path) -> Result<Option<ParsedEvents>> {
    match std::fs::metadata(path) {
        Ok(_) => parse_typed_events(path).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(crate::error::TracePilotError::io_context(
            "Failed to stat",
            path.display(),
            e,
        )),
    }
}
