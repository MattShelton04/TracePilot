//! Core turn reconstruction state machine.
//!
//! This module contains [`TurnReconstructor`], which processes a chronologically-ordered
//! stream of events and produces reconstructed conversation turns.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use crate::models::conversation::{ConversationTurn, TurnSessionEvent};
use crate::models::event_types::{SessionEventType, UserMessageData};
use crate::parsing::events::{SessionEffortTracker, TypedEvent, TypedEventData};

use super::postprocess::{
    correct_turn_models, finalize_subagent_completion, infer_subagent_models,
    resolve_agent_display_names,
};

mod agent_control;
mod agent_messages;
mod background_shells;
mod index_tracker;
mod messages;
mod ownership;
mod session_events;
mod skills;
mod state;
mod tool_exec;

#[cfg(test)]
mod tests;

pub use index_tracker::TurnIndexTracker;
pub(crate) use state::new_turn;

/// Encapsulated state machine for reconstructing conversation turns from events.
///
/// Holds all mutable state needed during reconstruction:
/// - `turns`: finalized turns
/// - `current_turn`: the in-progress turn (if any)
/// - `tool_call_intentions`: maps `tool_call_id → intention_summary` from assistant messages
/// - `tool_call_index`: maps `tool_call_id → (turn_index, tool_call_index)` for O(1) lookups
///
/// The `turn_index` in the index uses `usize::MAX` as a sentinel for "in current_turn"
/// (since current_turn hasn't been pushed to `turns` yet).
pub struct TurnReconstructor {
    pub(crate) turns: Vec<ConversationTurn>,
    pub(crate) current_turn: Option<ConversationTurn>,
    pub(crate) tool_call_intentions: HashMap<String, String>,
    /// Maps tool_call_id → (turn_index, tool_call_index).
    /// `turn_index == CURRENT_TURN_SENTINEL` means the tool call is in `current_turn`.
    pub(crate) tool_call_index: HashMap<String, (usize, usize)>,
    /// Maps raw tool execution event ids to their tool_call_id so follow-up
    /// events (for example `skill.invoked`) can attach to the originating row.
    pub(crate) tool_event_to_call_id: HashMap<String, String>,
    /// Shell id → the tool_call_ids of unsettled calls that started it in
    /// the background, oldest first (Copilot reuses shell ids).
    pub(crate) background_shells: HashMap<String, Vec<String>>,
    /// Agent instance UUID → launching tool-call ID (older logs used the same ID).
    pub(crate) agent_owners: HashMap<String, String>,
    /// Launches whose actual lifecycle has started, as opposed to pending task tools.
    pub(crate) started_subagents: std::collections::HashSet<String>,
    /// After a Copilot write_agent, initial-invocation terminal events cannot settle the queue.
    pub(crate) followup_agents: std::collections::HashSet<String>,
    /// Subagents that have received a message; the first one is the launch prompt.
    pub(crate) messaged_agents: std::collections::HashSet<String>,
    pub(crate) authoritative_subagent_models: std::collections::HashSet<String>,
    pub(crate) explicit_turn_models: HashMap<usize, String>,
    /// Tracks the most recent session-level model, so new turns inherit it.
    pub(crate) session_model: Option<String>,
    /// The model auto mode last chose, so repeated choices are shown once.
    pub(crate) auto_model_choice: Option<String>,
    /// The main agent's reasoning effort, so each turn records the one it ran at.
    pub(crate) effort: SessionEffortTracker,
    /// Session events buffered while no turn is active.
    /// Flushed into the next real turn when one is opened.
    pub(crate) pending_session_events: Vec<TurnSessionEvent>,
    /// System message contents buffered while no turn is active.
    /// Flushed into the next real turn when one is opened.
    pub(crate) pending_system_messages: Vec<String>,
    /// Timestamp of the first pending system message — used as fallback when
    /// building a synthetic turn in sessions that have no real turns.
    pub(crate) pending_system_messages_ts: Option<DateTime<Utc>>,
    /// Skill invocations awaiting synthetic `<skill-context>`
    /// `user.message` that should be folded instead of rendered as user input.
    pub(crate) pending_skill_invocations: HashMap<String, PendingSkillInvocation>,
    /// A `session.resume` row can absorb the next resume: no user, assistant
    /// or tool event has happened since it was recorded.
    pub(crate) resume_row_open: bool,
    /// While the open turn is a slash command the model has not answered:
    /// the log positions of the system messages it printed since (its output).
    pub(crate) local_command_output: Option<Vec<usize>>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingSkillInvocation {
    pub(crate) event_id: String,
    pub(crate) name: Option<String>,
    pub(crate) content: Option<String>,
    pub(crate) attached_tool_call_id: Option<String>,
}

pub(crate) const CURRENT_TURN_SENTINEL: usize = usize::MAX;

impl Default for TurnReconstructor {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnReconstructor {
    pub fn new() -> Self {
        Self {
            turns: Vec::new(),
            current_turn: None,
            tool_call_intentions: HashMap::new(),
            tool_call_index: HashMap::new(),
            tool_event_to_call_id: HashMap::new(),
            background_shells: HashMap::new(),
            agent_owners: HashMap::new(),
            started_subagents: std::collections::HashSet::new(),
            followup_agents: std::collections::HashSet::new(),
            messaged_agents: std::collections::HashSet::new(),
            authoritative_subagent_models: std::collections::HashSet::new(),
            explicit_turn_models: HashMap::new(),
            session_model: None,
            auto_model_choice: None,
            effort: SessionEffortTracker::default(),
            pending_session_events: Vec::new(),
            pending_system_messages: Vec::new(),
            pending_system_messages_ts: None,
            pending_skill_invocations: HashMap::new(),
            resume_row_open: false,
            local_command_output: None,
        }
    }

    /// Process a single event, advancing the state machine.
    pub fn process(&mut self, event: &TypedEvent, event_index: usize) {
        self.register_agent_owner(event);
        self.effort.observe(event);
        let kind = event.raw.event_type.as_str();
        if ["user.", "assistant.", "tool.", "subagent."]
            .iter()
            .any(|prefix| kind.starts_with(prefix))
        {
            self.resume_row_open = false;
        }
        if ["assistant.", "tool.", "subagent."]
            .iter()
            .any(|prefix| kind.starts_with(prefix))
        {
            // The model answered, so the open turn is no local command.
            self.local_command_output = None;
        }
        // A subagent has its own conversation loop. Its prompts, boundaries and
        // system prompt must never close, replace or seed the main conversation
        // turn; its prompts are recorded as messages delivered to that agent.
        if event.raw.agent_id.is_some()
            && let TypedEventData::UserMessage(data) = &event.typed_data
        {
            self.handle_agent_inbound_message(event, event_index, data);
            return;
        }
        if event.raw.agent_id.is_some()
            && matches!(
                event.typed_data,
                TypedEventData::TurnStart(_)
                    | TypedEventData::TurnEnd(_)
                    | TypedEventData::SystemMessage(_)
                    | TypedEventData::ModelChange(_)
                    | TypedEventData::Abort(_)
                    | TypedEventData::CompactionStart(_)
                    | TypedEventData::CompactionComplete(_)
            )
        {
            return;
        }
        match (&event.event_type, &event.typed_data) {
            (SessionEventType::UserMessage, TypedEventData::UserMessage(data)) => {
                self.handle_user_message(event, event_index, data);
            }
            (SessionEventType::AssistantTurnStart, TypedEventData::TurnStart(data)) => {
                self.handle_assistant_turn_start(event, data);
            }
            (SessionEventType::AssistantMessage, TypedEventData::AssistantMessage(data)) => {
                self.handle_assistant_message(event, event_index, data);
            }
            (SessionEventType::ToolExecutionStart, TypedEventData::ToolExecutionStart(data)) => {
                self.handle_tool_execution_start(event, event_index, data);
            }
            (
                SessionEventType::ToolExecutionComplete,
                TypedEventData::ToolExecutionComplete(data),
            ) => {
                self.handle_tool_execution_complete(event, data);
            }
            (SessionEventType::SubagentStarted, TypedEventData::SubagentStarted(data)) => {
                self.handle_subagent_started(event, event_index, data);
            }
            (SessionEventType::SubagentConfigured, TypedEventData::SubagentConfigured(data)) => {
                let owner = self.event_owner(event);
                if let Some(tc) = self.find_tool_call_mut(owner.as_deref())
                    && !tc.is_complete
                    && data.model.is_some()
                {
                    tc.model = data.model.clone();
                    if let Some(owner) = owner {
                        self.authoritative_subagent_models.insert(owner);
                    }
                }
            }
            (SessionEventType::SubagentCompleted, TypedEventData::SubagentCompleted(data)) => {
                if data
                    .tool_call_id
                    .as_ref()
                    .is_some_and(|id| self.followup_agents.contains(id))
                    && data.cancelled != Some(true)
                {
                    return;
                }
                self.handle_subagent_terminal(
                    data.tool_call_id.as_deref(),
                    event.raw.timestamp,
                    data.cancelled != Some(true),
                    if data.cancelled == Some(true) {
                        Some("Cancelled")
                    } else {
                        None
                    },
                    data.model.as_deref(),
                    data.duration_ms,
                    data.total_tokens,
                    data.total_tool_calls,
                );
                if let Some(tc) = self.find_tool_call_mut(data.tool_call_id.as_deref()) {
                    tc.cancelled = data.cancelled;
                    if data.cancelled == Some(true) {
                        tc.agent_status = Some("cancelled".into());
                    }
                }
            }
            (SessionEventType::SubagentFailed, TypedEventData::SubagentFailed(data)) => {
                self.handle_subagent_terminal(
                    data.tool_call_id.as_deref(),
                    event.raw.timestamp,
                    false,
                    data.error.as_deref(),
                    data.model.as_deref(),
                    data.duration_ms,
                    data.total_tokens,
                    data.total_tool_calls,
                );
            }
            (SessionEventType::AssistantTurnEnd, TypedEventData::TurnEnd(data)) => {
                self.handle_assistant_turn_end(event, data);
            }
            (SessionEventType::SessionModelChange, TypedEventData::ModelChange(data)) => {
                self.handle_session_model_change(event, data);
            }
            (
                SessionEventType::SessionAutoModeResolved,
                TypedEventData::SessionAutoModeResolved(data),
            ) => {
                self.handle_auto_mode_resolved(event, data);
            }
            (SessionEventType::ModelCall, TypedEventData::ModelCall(data)) => {
                let (turn, _) = self.turn_for_event(event);
                turn.usage.get_or_insert_with(Default::default).add(data);
            }
            (SessionEventType::Abort, TypedEventData::Abort(_data)) => {
                self.finalize_aborted_turn(event.raw.timestamp);
            }
            (SessionEventType::AssistantReasoning, TypedEventData::AssistantReasoning(data)) => {
                self.handle_assistant_reasoning(event, event_index, data);
            }
            (SessionEventType::SessionError, TypedEventData::SessionError(data)) => {
                self.handle_session_error(event, data);
            }
            (SessionEventType::SessionWarning, TypedEventData::SessionWarning(data)) => {
                self.handle_session_warning(event, data);
            }
            (SessionEventType::SessionCompactionStart, TypedEventData::CompactionStart(_data)) => {
                self.handle_session_compaction_start(event);
            }
            (
                SessionEventType::SessionCompactionComplete,
                TypedEventData::CompactionComplete(data),
            ) => {
                self.handle_session_compaction_complete(event, data);
            }
            (SessionEventType::SessionTruncation, TypedEventData::SessionTruncation(data)) => {
                self.handle_session_truncation(event, data);
            }
            (SessionEventType::SessionPlanChanged, TypedEventData::PlanChanged(data)) => {
                self.handle_session_plan_changed(event, data);
            }
            (SessionEventType::SessionModeChanged, TypedEventData::SessionModeChanged(data)) => {
                self.handle_session_mode_changed(event, data);
            }
            (SessionEventType::SessionStart, TypedEventData::SessionStart(data)) => {
                self.handle_session_start(event, data);
            }
            (SessionEventType::SessionResume, TypedEventData::SessionResume(data)) => {
                self.handle_session_resume(event, data);
            }
            (SessionEventType::SystemMessage, TypedEventData::SystemMessage(data)) => {
                self.handle_system_message(event, event_index, data);
            }
            (SessionEventType::SystemNotification, TypedEventData::SystemNotification(data)) => {
                self.handle_system_notification(event, data);
            }
            (SessionEventType::PermissionRequested, TypedEventData::PermissionRequested(data)) => {
                self.handle_permission_requested(event, data);
            }
            (SessionEventType::PermissionCompleted, TypedEventData::PermissionCompleted(data)) => {
                self.handle_permission_completed(event, data);
            }
            (SessionEventType::SkillInvoked, TypedEventData::SkillInvoked(data)) => {
                self.handle_skill_invoked(event, data);
            }
            (SessionEventType::SkillInvokedRef, TypedEventData::SkillInvokedRef(data)) => {
                self.handle_skill_invoked_ref(event, data);
            }
            (
                SessionEventType::SkillContextDelivered,
                TypedEventData::SkillContextDelivered(data),
            ) => {
                let length = data.content.as_deref().map(|c| c.chars().count());
                self.handle_skill_context_delivered(event, length);
            }
            (
                SessionEventType::SkillContextDeliveredRef,
                TypedEventData::SkillContextDeliveredRef(data),
            ) => {
                let length = data.delivered_content().map(|c| c.chars().count());
                self.handle_skill_context_delivered(event, length);
            }
            (
                SessionEventType::ExternalToolRequested,
                TypedEventData::ExternalToolRequested(data),
            ) => {
                self.handle_external_tool_requested(event, data);
            }
            _ => {}
        }
    }

    pub fn finalize(mut self) -> Vec<ConversationTurn> {
        self.finalize_current_turn(false, None);

        // Attach any remaining buffered session events to the last turn,
        // or create a synthetic turn if no turns exist (e.g., failed-start sessions).
        if !self.pending_session_events.is_empty() || !self.pending_system_messages.is_empty() {
            if let Some(last) = self.turns.last_mut() {
                last.session_events.append(&mut self.pending_session_events);
                // A command's output stays the turn's trailing system messages.
                let at = last.system_messages.len() - last.command_output_event_indices.len();
                last.system_messages
                    .splice(at..at, self.pending_system_messages.drain(..));
            } else {
                let ts = self
                    .pending_session_events
                    .first()
                    .and_then(|e| e.timestamp)
                    .or(self.pending_system_messages_ts);
                let mut turn = new_turn(0, ts, None, None, None, None);
                turn.session_events.append(&mut self.pending_session_events);
                turn.system_messages
                    .append(&mut self.pending_system_messages);
                self.turns.push(turn);
            }
        }

        infer_subagent_models(&mut self.turns, &self.authoritative_subagent_models);
        finalize_subagent_completion(&mut self.turns);
        correct_turn_models(&mut self.turns, &self.explicit_turn_models);
        resolve_agent_display_names(&mut self.turns);
        for turn in &mut self.turns {
            if turn.output_tokens.is_none()
                && let Some(usage) = turn.usage
            {
                turn.output_tokens = Some(usage.output_tokens);
            }
        }
        self.turns
    }
}

impl PendingSkillInvocation {
    pub(crate) fn matches_context_message(
        &self,
        event: &TypedEvent,
        data: &UserMessageData,
    ) -> bool {
        if event.raw.parent_id.as_deref() != Some(self.event_id.as_str()) {
            return false;
        }

        let Some(content) = data.content.as_deref().map(str::trim_start) else {
            return false;
        };
        if !content.starts_with("<skill-context") {
            return false;
        }
        if let Some(name) = self.name.as_deref()
            && !content.contains(&format!("name=\"{name}\""))
            && !content.contains(&format!("name='{name}'"))
        {
            return false;
        }
        if let Some(skill_content) = self.content.as_deref()
            && !skill_content.trim().is_empty()
            && !content.contains(skill_content)
        {
            return false;
        }

        true
    }
}
