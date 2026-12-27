//! C5: recorded metadata and cumulative snapshot + de-duplicated tail usage.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::prompts::without_paste_tags;
use super::records::{Blocks, Rec, block_type};
use super::{ClaudeCallUsage, ClaudeParse, NativePosition};
use crate::ids::SessionId;
use crate::models::conversation::ConversationTurn;
use crate::models::event_types::{CodeChanges, ModelMetricDetail, RequestMetrics, UsageMetrics};
use crate::models::session_summary::SessionSummary;
use crate::parsing::events::RawEvent;
use crate::provider::{CostBasis, CostFigure, CostUnit, MetricsCoverage, SessionMetrics};
use crate::summary::summary_from_events;

/// Lightweight session metadata harvested from native records during translation
/// so compact indexing parses can drop raw native JSON immediately without
/// losing any summary or code-change fields.
#[derive(Debug, Clone, Default)]
pub(super) struct NativeSummaryMeta {
    created_at: Option<DateTime<Utc>>,
    updated_at: Option<DateTime<Utc>>,
    cwd: Option<String>,
    branch: Option<String>,
    origin: Option<String>,
    custom_title: Option<String>,
    title: Option<String>,
    agent_name: Option<String>,
    pr_repository: Option<String>,
    prompt: Option<String>,
    command: Option<String>,
    edit_files: BTreeSet<String>,
    patch_edits: Vec<PatchEdit>,
}

#[derive(Debug, Clone)]
struct PatchEdit {
    message_id: Option<String>,
    added: u64,
    removed: u64,
}

/// Harvest all native-record metadata needed by [`summarize`] in a single
/// borrowed pass before the native JSON trees are dropped or attached.
pub(super) fn extract_native_meta(
    events: &[RawEvent],
    natives: &[Option<Arc<Value>>],
    positions: &[Option<NativePosition>],
) -> NativeSummaryMeta {
    let mut meta = NativeSummaryMeta::default();
    let mut edit_calls: HashMap<(Option<&str>, &str), Option<String>> = HashMap::new();
    let mut seen_edit_lines: HashSet<(Option<&str>, usize)> = HashSet::new();

    for ((event, native), position) in events.iter().zip(natives).zip(positions) {
        let (Some(native), Some(position)) = (native.as_deref(), position.as_ref()) else {
            continue;
        };
        let rec = Rec(native);
        let kind = rec.kind();

        if position.file_agent_id.is_none() {
            if let Some(ts) = rec.timestamp() {
                meta.created_at = Some(meta.created_at.map_or(ts, |old| old.min(ts)));
                meta.updated_at = Some(meta.updated_at.map_or(ts, |old| old.max(ts)));
            }
            // Metadata follows file order, even when its wall clock goes backwards.
            if let Some(cwd) = nonempty(&native["cwd"]) {
                meta.cwd = Some(cwd);
            }
            let git = native.pointer("/serverClassifierContext/context/git_state");
            if let Some(branch) =
                nonempty(&native["gitBranch"]).or_else(|| git.and_then(|g| nonempty(&g["branch"])))
            {
                meta.branch = Some(branch);
            }
            if let Some(repository) = git
                .and_then(|g| g.pointer("/visibility/origin/remote"))
                .and_then(nonempty)
            {
                meta.origin = Some(repository);
            }
            match kind {
                "custom-title" => {
                    if let Some(value) = nonempty(&native["customTitle"]) {
                        meta.custom_title = Some(value);
                    }
                }
                "ai-title" => {
                    if let Some(value) = nonempty(&native["aiTitle"]) {
                        meta.title = Some(value);
                    }
                }
                "agent-name" => {
                    if let Some(value) = nonempty(&native["agentName"]) {
                        meta.agent_name = Some(value);
                    }
                }
                "pr-link" => {
                    if let Some(value) = nonempty(&native["prRepository"]) {
                        meta.pr_repository = Some(value);
                    }
                }
                _ => {}
            }
            if event.event_type == "user.message" && !position.abandoned {
                let source = event.data["source"].as_str().unwrap_or("");
                if meta.prompt.is_none() && source == "user" {
                    meta.prompt = nonempty(&event.data["content"])
                        .map(|text| without_paste_tags(&text))
                        .filter(|text| !text.is_empty());
                } else if meta.command.is_none() && source.starts_with("command-") {
                    meta.command = nonempty(&event.data["content"]);
                }
            }
        }

        let owner = position.file_agent_id.as_deref();
        // One native record can back multiple canonical events. Rewound
        // records still changed disk, even though they have no canonical success.
        if !seen_edit_lines.insert((owner, position.line)) {
            continue;
        }
        if kind == "attachment" && rec.ptr_str("/attachment/type") == Some("edited_text_file") {
            if let Some(path) = nonempty(&native["attachment"]["filename"]) {
                meta.edit_files.insert(path);
            }
            continue;
        }
        let Blocks::Array(blocks) = rec.blocks() else {
            continue;
        };
        if kind == "assistant" {
            for block in blocks {
                if block_type(block) == "tool_use"
                    && matches!(
                        block["name"].as_str(),
                        Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit")
                    )
                    && let Some(id) = block["id"].as_str().filter(|id| !id.is_empty())
                {
                    edit_calls.insert((owner, id), rec.message_id().map(str::to_string));
                }
            }
        } else if kind == "user" {
            let mut results = blocks.iter().filter(|b| block_type(b) == "tool_result");
            // A record-level toolUseResult cannot identify which result owns
            // it when several results share that record (the WP9 rule).
            let (Some(result), None) = (results.next(), results.next()) else {
                continue;
            };
            if result["is_error"] != true
                && let Some(message_id) = result["tool_use_id"]
                    .as_str()
                    .and_then(|id| edit_calls.get(&(owner, id)))
                && let Some(path) = nonempty(&native["toolUseResult"]["filePath"])
            {
                meta.edit_files.insert(path);
                if let Some((added, removed)) = patch_lines(&native["toolUseResult"]) {
                    meta.patch_edits.push(PatchEdit {
                        message_id: message_id.clone(),
                        added,
                        removed,
                    });
                }
            }
        }
    }

    meta
}

pub(super) fn summarize(
    id: &SessionId,
    parsed: &ClaudeParse,
) -> (
    SessionSummary,
    Vec<ConversationTurn>,
    Option<SessionMetrics>,
) {
    let (mut summary, turns) = summary_from_events(id, &parsed.events);
    summary.has_events = true;
    let meta = &parsed.native_meta;
    if let Some(ts) = meta.created_at {
        summary.created_at = Some(summary.created_at.map_or(ts, |old| old.min(ts)));
    }
    if let Some(ts) = meta.updated_at {
        summary.updated_at = Some(summary.updated_at.map_or(ts, |old| old.max(ts)));
    }
    if let Some(cwd) = meta.cwd.clone() {
        summary.cwd = Some(cwd);
    }
    if let Some(branch) = meta.branch.clone() {
        summary.branch = Some(branch);
    }
    // Request records make no event but still date the session.
    for (_, ts) in &parsed.request_times {
        summary.created_at = Some(summary.created_at.map_or(*ts, |old| old.min(*ts)));
        summary.updated_at = Some(summary.updated_at.map_or(*ts, |old| old.max(*ts)));
    }
    // A session of slash commands only, with no prompt and no model call, is
    // empty, like a Copilot session nobody typed into: "hide empty" hides it,
    // and it is untitled unless renamed. One whose command ran the model
    // (`/init`) is named after that command.
    let empty = meta.prompt.is_none() && parsed.calls.is_empty();
    if empty {
        summary.turn_count = Some(0);
    }
    let command = meta.command.clone().filter(|_| !empty);
    // The user's own name (`/rename`) beats the generated one, whichever came
    // last.
    summary.summary = meta
        .custom_title
        .clone()
        .or_else(|| meta.title.clone())
        .or_else(|| meta.agent_name.clone())
        .or_else(|| meta.prompt.clone())
        .or(command);
    summary.repository = meta.origin.clone().or_else(|| meta.pr_repository.clone());
    if let Some(start) = parsed
        .cost_snapshots
        .last()
        .and_then(|s| s.start_time)
        .and_then(|ms| i64::try_from(ms).ok())
        .and_then(DateTime::from_timestamp_millis)
    {
        summary.created_at = Some(summary.created_at.map_or(start, |old| old.min(start)));
    }
    let metrics = metrics(parsed, &summary);
    summary.shutdown_metrics = metrics.clone().map(Into::into);
    (summary, turns, metrics)
}

fn nonempty(value: &serde_json::Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn detail() -> ModelMetricDetail {
    ModelMetricDetail {
        requests: None,
        usage: Some(UsageMetrics {
            input_tokens: Some(0),
            output_tokens: Some(0),
            cache_read_tokens: Some(0),
            cache_write_tokens: Some(0),
            reasoning_tokens: None,
        }),
        total_nano_aiu: None,
        token_details: None,
    }
}

fn metrics(parsed: &ClaudeParse, summary: &SessionSummary) -> Option<SessionMetrics> {
    let snapshot = parsed.cost_snapshots.last();
    if snapshot.is_none() && parsed.calls.is_empty() {
        return None;
    }
    let mut models: HashMap<String, ModelMetricDetail> = HashMap::new();
    if let Some(snapshot) = snapshot {
        for (model, usage) in &snapshot.model_usage {
            let mut model_detail = detail();
            model_detail.usage = Some(UsageMetrics {
                input_tokens: Some(
                    usage.input_tokens
                        + usage.cache_read_input_tokens
                        + usage.cache_creation_input_tokens,
                ),
                output_tokens: Some(usage.output_tokens),
                cache_read_tokens: Some(usage.cache_read_input_tokens),
                cache_write_tokens: Some(usage.cache_creation_input_tokens),
                reasoning_tokens: usage.thinking_tokens,
            });
            models.insert(model.clone(), model_detail);
        }
    }
    // Calls join their model's row under the snapshot's name for it.
    let key = |call: &ClaudeCallUsage| {
        let model = call.model.as_deref().unwrap_or_default();
        snapshot.map_or_else(|| model.to_string(), |s| s.model_key(model))
    };
    // Snapshots have no request counts. Preserve the observed counts separately
    // from their cumulative token totals; side models have no recorded count.
    for call in &parsed.calls {
        let model = models.entry(key(call)).or_insert_with(detail);
        let requests = model.requests.get_or_insert(RequestMetrics {
            count: Some(0),
            cost: None,
        });
        requests.count = Some(requests.count.unwrap_or(0) + 1);
    }
    let tail: Vec<_> = if snapshot.is_some() {
        parsed.uncovered_calls().collect()
    } else {
        parsed.calls.iter().collect()
    };
    for call in &tail {
        if let Some(usage) = models
            .get_mut(&key(call))
            .and_then(|model| model.usage.as_mut())
        {
            usage.input_tokens = Some(usage.input_tokens.unwrap_or(0) + call.inclusive_input());
            usage.output_tokens = Some(usage.output_tokens.unwrap_or(0) + call.output_tokens);
            usage.cache_read_tokens =
                Some(usage.cache_read_tokens.unwrap_or(0) + call.cache_read_tokens);
            usage.cache_write_tokens =
                Some(usage.cache_write_tokens.unwrap_or(0) + call.cache_write_tokens);
            usage.reasoning_tokens =
                Some(usage.reasoning_tokens.unwrap_or(0) + call.reasoning_tokens);
        }
    }
    let snapshot_cost = snapshot
        .and_then(|s| s.total_cost_usd)
        .map(|amount| CostFigure {
            amount,
            unit: CostUnit::Usd,
            basis: CostBasis::ProviderEstimate,
        });
    let cost = if tail.is_empty() {
        snapshot_cost
    } else {
        let base = if snapshot.is_some() {
            snapshot_cost.map(|c| c.amount)
        } else {
            Some(0.0)
        };
        base.and_then(|base| {
            tail.iter().try_fold(base, |total, call| {
                super::pricing::estimate_native(call).map(|amount| total + amount)
            })
        })
        .map(super::pricing::estimate)
    };
    let Edits {
        files,
        lines,
        tail_lines,
    } = edits(parsed);
    // Claude Code writes its own line totals into `cost-state` on exit. Edits
    // it has not covered (a running session, or a run that has not exited or
    // was killed) are counted from their results' patches, which is how
    // Claude Code counts them, on top of the last snapshot like tokens.
    let (lines_added, lines_removed) = match snapshot {
        Some(s) => (
            s.total_lines_added.map(|n| n + tail_lines.0),
            s.total_lines_removed.map(|n| n + tail_lines.1),
        ),
        None => lines.unzip(),
    };
    let code_changes = (snapshot.is_some() || !files.is_empty()).then(|| CodeChanges {
        lines_added,
        lines_removed,
        files_modified: (!files.is_empty()).then(|| files.into_iter().collect()),
    });
    // API time the snapshot does not cover (all of it without one) is
    // estimated per call from transcript timestamps. Wall-clock and tool time
    // stay the snapshot's: a resumed run's start and exit are not recorded.
    let tail_api_duration = tail
        .iter()
        .filter_map(|call| call.api_duration_ms())
        .reduce(|total, ms| total + ms);
    let (api_duration, duration) = match snapshot {
        Some(s) => (
            s.total_api_duration_ms
                .map(|ms| ms + tail_api_duration.unwrap_or(0)),
            s.total_duration_ms,
        ),
        None => (
            tail_api_duration,
            summary
                .created_at
                .zip(summary.updated_at)
                .and_then(|(start, end)| u64::try_from((end - start).num_milliseconds()).ok()),
        ),
    };
    Some(SessionMetrics {
        total_api_duration_ms: api_duration,
        total_api_duration_without_retries_ms: snapshot
            .and_then(|s| s.total_api_duration_without_retries_ms),
        total_tool_duration_ms: snapshot.and_then(|s| s.total_tool_duration_ms),
        total_duration_ms: duration,
        session_start_time: snapshot.and_then(|s| s.start_time).or_else(|| {
            summary
                .created_at
                .and_then(|t| u64::try_from(t.timestamp_millis()).ok())
        }),
        current_model: summary.current_model.clone(),
        model_metrics: models,
        code_changes,
        cost,
        coverage: Some(MetricsCoverage {
            partial: true,
            snapshot_line: snapshot.map(|s| s.line),
            recorded_calls: parsed.calls.len(),
            tail_calls: tail.len(),
            unfinished_tail_calls: tail.iter().filter(|c| c.stop_reason.is_none()).count(),
            snapshot_cost,
        }),
        model_costs: super::segments::model_costs(parsed),
        segments: super::segments::run_segments(parsed),
    })
}

/// What the session's successful edits changed.
struct Edits {
    files: BTreeSet<String>,
    /// Lines added and removed by the edit results that carry a patch, `None`
    /// when none does.
    lines: Option<(u64, u64)>,
    /// The part of `lines` from edits made by calls the last snapshot does
    /// not cover ([`ClaudeParse::uncovered_calls`]).
    tail_lines: (u64, u64),
}

fn edits(parsed: &ClaudeParse) -> Edits {
    let tail: HashSet<&str> = parsed
        .uncovered_calls()
        .map(|call| call.message_id.as_str())
        .collect();
    let mut lines: Option<(u64, u64)> = None;
    let mut tail_lines = (0, 0);
    for patch in &parsed.native_meta.patch_edits {
        let total = lines.get_or_insert((0, 0));
        total.0 += patch.added;
        total.1 += patch.removed;
        if patch
            .message_id
            .as_deref()
            .is_some_and(|m| tail.contains(m))
        {
            tail_lines.0 += patch.added;
            tail_lines.1 += patch.removed;
        }
    }
    Edits {
        files: parsed.native_meta.edit_files.clone(),
        lines,
        tail_lines,
    }
}

/// Lines an edit result added and removed: its `structuredPatch` hunks, or
/// every line of a file `Write` created (whose patch is empty).
fn patch_lines(result: &serde_json::Value) -> Option<(u64, u64)> {
    let hunks = result["structuredPatch"].as_array()?;
    if hunks.is_empty() {
        let content = result["content"]
            .as_str()
            .filter(|_| result["type"] == "create")?;
        return Some((content.lines().count() as u64, 0));
    }
    let mut counts = (0, 0);
    for line in hunks.iter().filter_map(|h| h["lines"].as_array()).flatten() {
        match line.as_str().and_then(|l| l.chars().next()) {
            Some('+') => counts.0 += 1,
            Some('-') => counts.1 += 1,
            _ => {}
        }
    }
    Some(counts)
}
