use serde::{Deserialize, Serialize};
use std::fmt;
use strum::{EnumCount, EnumString, IntoStaticStr};

/// All known session event types, plus an `Unknown` catch-all for forward compatibility.
///
/// Wire-format strings are specified via `#[strum(serialize = "...")]` attributes.
/// Use `.to_string()` to get the wire string, or `"wire.name".parse()` to convert.
///
/// The `Unknown` variant with `#[strum(default)]` captures any unrecognized string,
/// ensuring forward compatibility with new Copilot CLI event types.
#[derive(Debug, Clone, PartialEq, Eq, EnumCount, EnumString, IntoStaticStr)]
pub enum SessionEventType {
    #[strum(serialize = "session.start")]
    SessionStart,
    #[strum(serialize = "session.shutdown")]
    SessionShutdown,
    #[strum(serialize = "session.compaction_start")]
    SessionCompactionStart,
    #[strum(serialize = "session.compaction_complete")]
    SessionCompactionComplete,
    #[strum(serialize = "session.plan_changed")]
    SessionPlanChanged,
    #[strum(serialize = "session.model_change")]
    SessionModelChange,
    #[strum(serialize = "session.info")]
    SessionInfo,
    #[strum(serialize = "session.context_changed")]
    SessionContextChanged,
    #[strum(serialize = "session.error")]
    SessionError,
    #[strum(serialize = "session.resume")]
    SessionResume,
    #[strum(serialize = "session.usage_checkpoint")]
    SessionUsageCheckpoint,
    #[strum(serialize = "session.session_limits_changed")]
    SessionLimitsChanged,
    #[strum(serialize = "session.workspace_file_changed")]
    SessionWorkspaceFileChanged,
    #[strum(serialize = "user.message")]
    UserMessage,
    #[strum(serialize = "assistant.message")]
    AssistantMessage,
    #[strum(serialize = "assistant.turn_start")]
    AssistantTurnStart,
    #[strum(serialize = "assistant.turn_end")]
    AssistantTurnEnd,
    #[strum(serialize = "tool.execution_start")]
    ToolExecutionStart,
    #[strum(serialize = "tool.execution_complete")]
    ToolExecutionComplete,
    #[strum(serialize = "tool.user_requested")]
    ToolUserRequested,
    #[strum(serialize = "subagent.started")]
    SubagentStarted,
    #[strum(serialize = "subagent.completed")]
    SubagentCompleted,
    #[strum(serialize = "subagent.failed")]
    SubagentFailed,
    #[strum(serialize = "system.notification")]
    SystemNotification,
    #[strum(serialize = "skill.invoked")]
    SkillInvoked,
    #[strum(serialize = "permission.requested")]
    PermissionRequested,
    #[strum(serialize = "permission.completed")]
    PermissionCompleted,
    #[strum(serialize = "external_tool.requested")]
    ExternalToolRequested,
    #[strum(serialize = "abort")]
    Abort,
    // ── New event types ──
    #[strum(serialize = "session.truncation")]
    SessionTruncation,
    #[strum(serialize = "assistant.reasoning")]
    AssistantReasoning,
    #[strum(serialize = "system.message")]
    SystemMessage,
    #[strum(serialize = "session.warning")]
    SessionWarning,
    #[strum(serialize = "session.mode_changed")]
    SessionModeChanged,
    #[strum(serialize = "session.task_complete")]
    SessionTaskComplete,
    #[strum(serialize = "subagent.selected")]
    SubagentSelected,
    #[strum(serialize = "subagent.deselected")]
    SubagentDeselected,
    #[strum(serialize = "hook.start")]
    HookStart,
    #[strum(serialize = "hook.end")]
    HookEnd,
    #[strum(serialize = "session.handoff")]
    SessionHandoff,
    #[strum(serialize = "session.import_legacy")]
    SessionImportLegacy,
    #[strum(serialize = "session.remote_steerable_changed")]
    SessionRemoteSteerableChanged,
    #[strum(serialize = "session.schedule_created")]
    SessionScheduleCreated,
    #[strum(serialize = "session.schedule_cancelled")]
    SessionScheduleCancelled,
    #[strum(serialize = "session.schedule_rearmed")]
    SessionScheduleRearmed,
    #[strum(serialize = "session.autopilot_objective_changed")]
    SessionAutopilotObjectiveChanged,
    #[strum(serialize = "session.mode_notice_delivered")]
    SessionModeNoticeDelivered,
    #[strum(serialize = "session.permissions_changed")]
    SessionPermissionsChanged,
    #[strum(serialize = "session.context_cleared")]
    SessionContextCleared,
    #[strum(serialize = "session.completion_receipt")]
    SessionCompletionReceipt,
    #[strum(serialize = "session.fusion_route_failed")]
    SessionFusionRouteFailed,
    #[strum(serialize = "session.fusion_resolved")]
    SessionFusionResolved,
    #[strum(serialize = "session.fusion_handoff")]
    SessionFusionHandoff,
    #[strum(serialize = "session.fusion_commit_started")]
    SessionFusionCommitStarted,
    #[strum(serialize = "session.fusion_completed")]
    SessionFusionCompleted,
    #[strum(serialize = "assistant.fusion_phase_completed")]
    AssistantFusionPhaseCompleted,
    #[strum(serialize = "assistant.fusion_phase_failed")]
    AssistantFusionPhaseFailed,
    #[strum(serialize = "tool_search.activated")]
    ToolSearchActivated,
    #[strum(serialize = "subagent.configured")]
    SubagentConfigured,
    #[strum(serialize = "session.binary_asset")]
    SessionBinaryAsset,
    #[strum(serialize = "session.auto_mode_resolved")]
    SessionAutoModeResolved,
    #[strum(serialize = "session.canvas.recorded")]
    SessionCanvasRecorded,
    #[strum(serialize = "session.canvas.removed")]
    SessionCanvasRemoved,
    // ── Copilot CLI 1.0.86–1.0.91 ──
    #[strum(serialize = "session.model_deselected")]
    SessionModelDeselected,
    #[strum(serialize = "session.fusion_change_checkpoint")]
    SessionFusionChangeCheckpoint,
    #[strum(serialize = "session.permission_recovery")]
    SessionPermissionRecovery,
    #[strum(serialize = "skill.invoked_ref")]
    SkillInvokedRef,
    #[strum(serialize = "skill.context_delivered")]
    SkillContextDelivered,
    #[strum(serialize = "skill.context_delivered_ref")]
    SkillContextDeliveredRef,
    #[strum(serialize = "permission.carriedForward")]
    PermissionCarriedForward,
    #[strum(serialize = "permission.messageAuthorization")]
    PermissionMessageAuthorization,
    #[strum(serialize = "permission.messageAuthorizationRead")]
    PermissionMessageAuthorizationRead,
    #[strum(serialize = "permission.messageAuthorizationDegraded")]
    PermissionMessageAuthorizationDegraded,
    #[strum(serialize = "permission.assentDetected")]
    PermissionAssentDetected,
    #[strum(serialize = "permission.contextualAuthorization")]
    PermissionContextualAuthorization,
    // ── Source-neutral additions (non-Copilot providers) ──
    #[strum(serialize = "tracepilot.model_call")]
    ModelCall,
    /// Catch-all for unrecognized event types from newer Copilot CLI versions.
    /// The contained string is the original wire-format type name.
    #[strum(default)]
    Unknown(String),
}

/// All known event type wire strings, for runtime introspection and validation.
pub const KNOWN_EVENT_TYPES: &[&str] = &[
    "session.start",
    "session.shutdown",
    "session.compaction_start",
    "session.compaction_complete",
    "session.plan_changed",
    "session.model_change",
    "session.info",
    "session.context_changed",
    "session.error",
    "session.resume",
    "session.usage_checkpoint",
    "session.session_limits_changed",
    "session.workspace_file_changed",
    "user.message",
    "assistant.message",
    "assistant.turn_start",
    "assistant.turn_end",
    "tool.execution_start",
    "tool.execution_complete",
    "tool.user_requested",
    "subagent.started",
    "subagent.completed",
    "subagent.failed",
    "system.notification",
    "skill.invoked",
    "permission.requested",
    "permission.completed",
    "external_tool.requested",
    "abort",
    // New event types
    "session.truncation",
    "assistant.reasoning",
    "system.message",
    "session.warning",
    "session.mode_changed",
    "session.task_complete",
    "subagent.selected",
    "subagent.deselected",
    "hook.start",
    "hook.end",
    "session.handoff",
    "session.import_legacy",
    "session.remote_steerable_changed",
    "session.schedule_created",
    "session.schedule_cancelled",
    "session.schedule_rearmed",
    "session.autopilot_objective_changed",
    "session.mode_notice_delivered",
    "session.permissions_changed",
    "session.context_cleared",
    "session.completion_receipt",
    "session.fusion_route_failed",
    "session.fusion_resolved",
    "session.fusion_handoff",
    "session.fusion_commit_started",
    "session.fusion_completed",
    "assistant.fusion_phase_completed",
    "assistant.fusion_phase_failed",
    "tool_search.activated",
    "subagent.configured",
    "session.binary_asset",
    "session.auto_mode_resolved",
    "session.canvas.recorded",
    "session.canvas.removed",
    "session.model_deselected",
    "session.fusion_change_checkpoint",
    "session.permission_recovery",
    "skill.invoked_ref",
    "skill.context_delivered",
    "skill.context_delivered_ref",
    "permission.carriedForward",
    "permission.messageAuthorization",
    "permission.messageAuthorizationRead",
    "permission.messageAuthorizationDegraded",
    "permission.assentDetected",
    "permission.contextualAuthorization",
    "tracepilot.model_call",
];

impl fmt::Display for SessionEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(s) => write!(f, "{}", s),
            // For known variants, strum's IntoStaticStr gives us the wire string
            other => {
                let s: &'static str = other.into();
                write!(f, "{}", s)
            }
        }
    }
}

/// Parse a wire-format event type string (e.g. `"session.start"`) into a
/// [`SessionEventType`]. Unknown strings are captured as `Unknown(s)`.
///
/// This is infallible because `#[strum(default)]` on `Unknown` catches all
/// unrecognized input.
impl SessionEventType {
    pub fn parse_wire(s: &str) -> Self {
        match s.parse() {
            Ok(event_type) => event_type,
            Err(_) => Self::Unknown(s.to_owned()),
        }
    }

    /// Borrow the wire-format event type string without allocating.
    #[inline]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Unknown(s) => s.as_str(),
            other => other.into(),
        }
    }
}

impl Serialize for SessionEventType {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SessionEventType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(SessionEventType::parse_wire(s.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::{KNOWN_EVENT_TYPES, SessionEventType};
    use std::collections::{BTreeSet, HashSet};
    use std::fs;
    use std::path::PathBuf;
    use strum::EnumCount;

    const TS_EVENTS_ARRAY_START: &str = "export const TRACEPILOT_KNOWN_EVENTS = [";
    const TS_EVENTS_ARRAY_END: &str = "] as const;";

    fn typescript_known_events_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/types/src/known-events.ts")
    }

    fn read_typescript_known_events() -> Vec<String> {
        let path = typescript_known_events_path();
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));

        let mut in_array = false;
        let mut saw_array_end = false;
        let mut events = Vec::new();
        for line in source.lines() {
            let trimmed = line.trim();
            if !in_array {
                if trimmed == TS_EVENTS_ARRAY_START {
                    in_array = true;
                }
                continue;
            }
            if trimmed == TS_EVENTS_ARRAY_END {
                saw_array_end = true;
                break;
            }
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if let Some(raw) = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.split('"').next())
            {
                events.push(raw.to_string());
            } else {
                panic!(
                    "unparseable line in TRACEPILOT_KNOWN_EVENTS array: {trimmed:?} in {}",
                    path.display()
                );
            }
        }

        assert!(
            in_array && saw_array_end && !events.is_empty(),
            "failed to parse TRACEPILOT_KNOWN_EVENTS array from {} (in_array={in_array}, saw_array_end={saw_array_end}, events={})",
            path.display(),
            events.len()
        );
        events
    }

    #[test]
    fn known_event_types_match_typescript_known_events() {
        let ts_events = read_typescript_known_events();

        let rust_set: BTreeSet<&str> = KNOWN_EVENT_TYPES.iter().copied().collect();
        let ts_set: BTreeSet<&str> = ts_events.iter().map(String::as_str).collect();

        let missing_in_ts: Vec<&str> = rust_set.difference(&ts_set).copied().collect();
        let extra_in_ts: Vec<&str> = ts_set.difference(&rust_set).copied().collect();

        assert!(
            missing_in_ts.is_empty() && extra_in_ts.is_empty(),
            "known-event set mismatch. missing_in_ts={missing_in_ts:?}, extra_in_ts={extra_in_ts:?}"
        );
    }

    #[test]
    fn known_event_types_are_unique() {
        let unique: HashSet<&str> = KNOWN_EVENT_TYPES.iter().copied().collect();
        assert_eq!(
            unique.len(),
            KNOWN_EVENT_TYPES.len(),
            "KNOWN_EVENT_TYPES contains duplicates"
        );
    }

    #[test]
    fn typescript_known_events_are_unique() {
        let ts_events = read_typescript_known_events();
        let unique: HashSet<&str> = ts_events.iter().map(String::as_str).collect();
        assert_eq!(
            unique.len(),
            ts_events.len(),
            "TRACEPILOT_KNOWN_EVENTS contains duplicates"
        );
    }

    #[test]
    fn known_event_types_roundtrip_through_enum() {
        for wire in KNOWN_EVENT_TYPES {
            let parsed = SessionEventType::parse_wire(wire);
            assert!(
                !matches!(parsed, SessionEventType::Unknown(_)),
                "KNOWN_EVENT_TYPES entry parsed as Unknown: {wire}"
            );
            assert_eq!(parsed.to_string(), *wire, "roundtrip mismatch for {wire}");
        }
    }

    #[test]
    fn known_event_types_cover_all_non_unknown_variants() {
        assert_eq!(
            KNOWN_EVENT_TYPES.len() + 1,
            SessionEventType::COUNT,
            "KNOWN_EVENT_TYPES must include every non-Unknown SessionEventType variant"
        );
    }
}
