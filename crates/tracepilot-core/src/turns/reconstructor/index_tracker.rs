//! Lightweight turn-number tracker for consumers (such as full-text search
//! extraction) that only need each event's canonical turn index without
//! constructing or cloning [`ConversationTurn`] payloads.
//!
//! Mirrors [`super::TurnReconstructor`]'s turn boundaries, agent ownership,
//! tool-call turn attribution, and `<skill-context>` folding using borrowed
//! `&str` keys and zero payload clones.

use std::collections::HashMap;

use crate::models::event_types::{SessionEventType, UserMessageData};
use crate::parsing::events::{TypedEvent, TypedEventData};

use super::CURRENT_TURN_SENTINEL;

/// Zero-cloning state machine tracking only turn numbers and tool/agent
/// ownership across a slice of [`TypedEvent`]s.
pub struct TurnIndexTracker<'a> {
    completed_turns: usize,
    has_current_turn: bool,
    agent_owners: HashMap<&'a str, &'a str>,
    tool_call_turn: HashMap<&'a str, usize>,
    current_turn_tools: Vec<&'a str>,
    // A skill tool has only one receipt slot. A newer receipt supersedes
    // the earlier one even if it references the completion rather than start.
    skill_events: HashMap<&'a str, &'a str>,
    skill_calls: HashMap<&'a str, Option<&'a str>>,
    pending_skills: HashMap<&'a str, PendingSkillRef<'a>>,
}

struct PendingSkillRef<'a> {
    name: Option<&'a str>,
    content: Option<&'a str>,
}

impl<'a> TurnIndexTracker<'a> {
    /// Seed agent ownership from a complete event slice before replaying,
    /// matching [`super::TurnReconstructor::with_agent_ownership`].
    pub fn with_agent_ownership(events: &'a [TypedEvent]) -> Self {
        let mut tracker = Self {
            completed_turns: 0,
            has_current_turn: false,
            agent_owners: HashMap::new(),
            tool_call_turn: HashMap::new(),
            current_turn_tools: Vec::new(),
            pending_skills: HashMap::new(),
            skill_events: HashMap::new(),
            skill_calls: HashMap::new(),
        };
        for event in events {
            tracker.register_agent_owner(event);
        }
        tracker
    }

    /// Current root turn index, if a turn is open.
    #[inline]
    pub fn active_turn_index(&self) -> Option<usize> {
        self.has_current_turn.then_some(self.completed_turns)
    }

    /// Destination turn index for searchable content after `process(event)`.
    #[inline]
    pub fn content_turn_index(&self, event: &TypedEvent) -> Option<usize> {
        let call_id = match &event.typed_data {
            TypedEventData::ToolExecutionStart(d) => d.tool_call_id.as_deref(),
            TypedEventData::ToolExecutionComplete(d) => d.tool_call_id.as_deref(),
            TypedEventData::SubagentStarted(d) => d.tool_call_id.as_deref(),
            _ => None,
        };
        let owner = self.event_owner(event);
        call_id
            .or(owner)
            .and_then(|id| self.tool_call_turn.get(id).copied())
            .map(|idx| {
                if idx == CURRENT_TURN_SENTINEL {
                    self.completed_turns
                } else {
                    idx
                }
            })
            .or_else(|| self.active_turn_index())
    }

    /// Advance turn-boundary state for one event.
    pub fn process(&mut self, event: &'a TypedEvent) {
        self.register_agent_owner(event);

        if event.raw.agent_id.is_some()
            && matches!(
                event.typed_data,
                TypedEventData::UserMessage(_)
                    | TypedEventData::TurnStart(_)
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

        if matches!(
            event.typed_data,
            TypedEventData::SkillInvoked(_) | TypedEventData::SkillInvokedRef(_)
        ) && let Some(parent) = event.raw.parent_id.as_deref()
            && let Some(call) = self.skill_events.get(parent)
            && let Some(slot) = self.skill_calls.get_mut(call)
            && let Some(previous) = std::mem::replace(slot, event.raw.id.as_deref())
        {
            self.pending_skills.remove(previous);
        }

        match (&event.event_type, &event.typed_data) {
            (SessionEventType::UserMessage, TypedEventData::UserMessage(data)) => {
                if let Some(parent_id) = event.raw.parent_id.as_deref()
                    && let Some(pending) = self.pending_skills.get(parent_id)
                    && matches_skill_context(pending.name, pending.content, data)
                {
                    self.pending_skills.remove(parent_id);
                    return;
                }
                self.finalize_current();
                self.has_current_turn = true;
            }
            (SessionEventType::AssistantTurnStart, TypedEventData::TurnStart(_)) => {
                self.has_current_turn = true;
            }
            (SessionEventType::AssistantMessage, TypedEventData::AssistantMessage(_))
            | (SessionEventType::ModelCall, TypedEventData::ModelCall(_)) => {
                let _ = self.turn_for_event(event);
            }
            (SessionEventType::AssistantReasoning, TypedEventData::AssistantReasoning(data)) => {
                if data
                    .content
                    .as_deref()
                    .is_some_and(|c| !c.trim().is_empty())
                {
                    let _ = self.turn_for_event(event);
                }
            }
            (SessionEventType::ToolExecutionStart, TypedEventData::ToolExecutionStart(data)) => {
                if let Some(id) = data.tool_call_id.as_deref()
                    && self.tool_call_turn.contains_key(id)
                {
                    return;
                }
                let turn_idx = self.turn_for_event(event);
                if let Some(id) = data.tool_call_id.as_deref() {
                    if data.tool_name.as_deref() == Some("skill") {
                        self.skill_calls.insert(id, None);
                        if let Some(start) = event.raw.id.as_deref() {
                            self.skill_events.insert(start, id);
                        }
                    }
                    self.tool_call_turn.insert(id, turn_idx);
                    if turn_idx == CURRENT_TURN_SENTINEL {
                        self.current_turn_tools.push(id);
                    }
                }
            }
            (
                SessionEventType::ToolExecutionComplete,
                TypedEventData::ToolExecutionComplete(data),
            ) => {
                if let (Some(end), Some(id)) =
                    (event.raw.id.as_deref(), data.tool_call_id.as_deref())
                    && self.skill_calls.contains_key(id)
                {
                    self.skill_events.insert(end, id);
                }
            }
            (SessionEventType::SubagentStarted, TypedEventData::SubagentStarted(data)) => {
                let exists = data
                    .tool_call_id
                    .as_deref()
                    .is_some_and(|id| self.tool_call_turn.contains_key(id));
                if !exists {
                    self.has_current_turn = true;
                    if let Some(id) = data.tool_call_id.as_deref() {
                        self.tool_call_turn.insert(id, CURRENT_TURN_SENTINEL);
                        self.current_turn_tools.push(id);
                    }
                }
            }
            (SessionEventType::AssistantTurnEnd, TypedEventData::TurnEnd(_))
            | (SessionEventType::Abort, TypedEventData::Abort(_)) => {
                self.finalize_current();
            }
            (SessionEventType::SkillInvoked, TypedEventData::SkillInvoked(data)) => {
                if let Some(id) = event.raw.id.as_deref() {
                    self.pending_skills.insert(
                        id,
                        PendingSkillRef {
                            name: data.name.as_deref(),
                            content: data.content.as_deref(),
                        },
                    );
                }
            }
            (SessionEventType::SkillInvokedRef, TypedEventData::SkillInvokedRef(data)) => {
                if let Some(id) = event.raw.id.as_deref() {
                    self.pending_skills.insert(
                        id,
                        PendingSkillRef {
                            name: data.name.as_deref(),
                            content: data.resolved_content.as_deref(),
                        },
                    );
                }
            }
            (SessionEventType::SkillContextDelivered, TypedEventData::SkillContextDelivered(_))
            | (
                SessionEventType::SkillContextDeliveredRef,
                TypedEventData::SkillContextDeliveredRef(_),
            ) => {
                if let Some(parent_id) = event.raw.parent_id.as_deref() {
                    self.pending_skills.remove(parent_id);
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn register_agent_owner(&mut self, event: &'a TypedEvent) {
        let Some(agent_id) = event.raw.agent_id.as_deref() else {
            return;
        };
        let tool_id = match &event.typed_data {
            TypedEventData::SubagentStarted(d) => d.tool_call_id.as_deref(),
            TypedEventData::SubagentCompleted(d) => d.tool_call_id.as_deref(),
            TypedEventData::SubagentFailed(d) => d.tool_call_id.as_deref(),
            TypedEventData::AssistantMessage(d) => d.parent_tool_call_id.as_deref(),
            TypedEventData::ToolExecutionStart(d) => d.parent_tool_call_id.as_deref(),
            TypedEventData::ToolExecutionComplete(d) => d.parent_tool_call_id.as_deref(),
            _ => None,
        };
        if let Some(tool_id) = tool_id {
            self.agent_owners.insert(agent_id, tool_id);
        }
    }

    #[inline]
    fn event_owner<'b>(&self, event: &'b TypedEvent) -> Option<&'b str>
    where
        'a: 'b,
    {
        let id = event.raw.agent_id.as_deref()?;
        Some(self.agent_owners.get(id).copied().unwrap_or(id))
    }

    #[inline]
    fn turn_for_event(&mut self, event: &TypedEvent) -> usize {
        if let Some(owner) = self.event_owner(event)
            && let Some(&turn_idx) = self.tool_call_turn.get(owner)
            && turn_idx != CURRENT_TURN_SENTINEL
        {
            return turn_idx;
        }
        self.has_current_turn = true;
        CURRENT_TURN_SENTINEL
    }

    fn finalize_current(&mut self) {
        self.pending_skills.clear();
        if self.has_current_turn {
            let finalized = self.completed_turns;
            for id in self.current_turn_tools.drain(..) {
                self.tool_call_turn.insert(id, finalized);
            }
            self.completed_turns += 1;
            self.has_current_turn = false;
        }
    }
}

pub(super) fn matches_skill_context(
    name: Option<&str>,
    skill_content: Option<&str>,
    data: &UserMessageData,
) -> bool {
    let Some(content) = data.content.as_deref().map(str::trim_start) else {
        return false;
    };
    if !content.starts_with("<skill-context") {
        return false;
    }
    if let Some(name) = name
        && !content.contains(&format!("name=\"{name}\""))
        && !content.contains(&format!("name='{name}'"))
    {
        return false;
    }
    if let Some(skill_content) = skill_content
        && !skill_content.trim().is_empty()
        && !content.contains(skill_content)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::TurnIndexTracker;
    use crate::testing::make_typed_event;
    use crate::turns::TurnReconstructor;

    #[test]
    fn tracker_matches_reconstructor_turn_indices_on_complex_stream() {
        let mut skill_ev = make_typed_event(
            "skill.invoked",
            json!({"name": "pdf", "content": "PDF instructions"}),
        );
        skill_ev.raw.id = Some("sk-1".into());
        let mut folded_user = make_typed_event(
            "user.message",
            json!({"content": "<skill-context name=\"pdf\">PDF instructions</skill-context>"}),
        );
        folded_user.raw.parent_id = Some("sk-1".into());
        let mut sub_msg = make_typed_event(
            "assistant.message",
            json!({"content": "delayed child reply", "parentToolCallId": "tc-sub"}),
        );
        sub_msg.raw.agent_id = Some("agent-uuid-1".into());

        let mut tool = make_typed_event(
            "tool.execution_start",
            json!({"toolCallId":"s","toolName":"skill"}),
        );
        tool.raw.id = Some("start".into());
        let mut first = skill_ev.clone();
        first.raw.id = Some("first".into());
        first.raw.parent_id = Some("start".into());
        let mut second = first.clone();
        second.raw.id = Some("second".into());
        let mut stale = folded_user.clone();
        stale.raw.parent_id = Some("first".into());
        let events = vec![
            make_typed_event("session.error", json!({"message": "pre-turn err"})),
            make_typed_event("user.message", json!({"content": "turn 0 prompt"})),
            skill_ev,
            folded_user,
            make_typed_event(
                "tool.execution_start",
                json!({"toolCallId": "tc-sub", "toolName": "task", "arguments": {"agent_type": "explore"}}),
            ),
            make_typed_event("assistant.turn_end", json!({"turnId": "0"})),
            make_typed_event("user.message", json!({"content": "turn 1 prompt"})),
            sub_msg,
            tool,
            first,
            second,
            stale,
            make_typed_event("abort", json!({})),
            make_typed_event("assistant.message", json!({"content": "orphan turn 2"})),
        ];

        let mut full = TurnReconstructor::with_agent_ownership(&events);
        let mut fast = TurnIndexTracker::with_agent_ownership(&events);
        for (idx, event) in events.iter().enumerate() {
            full.process(event, idx);
            fast.process(event);
            assert_eq!(
                fast.active_turn_index(),
                full.active_turn_index(),
                "active_turn_index mismatch at event {idx}"
            );
            assert_eq!(
                fast.content_turn_index(event),
                full.content_turn_index(event),
                "content_turn_index mismatch at event {idx}"
            );
        }
    }
}
