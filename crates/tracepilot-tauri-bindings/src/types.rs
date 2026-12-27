//! Shared DTO types returned by Tauri IPC commands.

use serde::Serialize;
use std::sync::{Arc, Mutex};
use tracepilot_core::SessionId;

mod pull_requests;

pub use pull_requests::*;

// ── LRU Turn Cache ──────────────────────────────────────────────────

/// The source state a cached entry was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceStamp {
    /// Opaque `SourceFingerprint::source_version`; entries are valid only
    /// while it is unchanged.
    pub version: String,
    /// The legacy freshness fields: Copilot's `events.jsonl` size and mtime,
    /// or the total size and latest mtime of another source's files.
    pub events_file_size: u64,
    pub events_file_mtime: Option<std::time::SystemTime>,
}

/// Cached IPC-ready turns for a single session, keyed by session ID in the LRU.
pub(crate) struct CachedTurns {
    pub turns: Arc<Vec<tracepilot_core::ConversationTurn>>,
    pub stamp: SourceStamp,
}

pub(crate) type TurnCache = Arc<Mutex<lru::LruCache<String, CachedTurns>>>;

/// Cached typed events for a single session, keyed by session ID in the LRU.
#[derive(Clone)]
pub(crate) struct CachedEvents {
    /// The Events inspector needs a complete payload for every event.
    pub has_raw_data: bool,
    pub events: Arc<Vec<tracepilot_core::parsing::events::TypedEvent>>,
    /// The display summary from the same load (populated upfront for non-Copilot
    /// sources, or lazily on first `get_session_detail` for Copilot).
    pub summary: Option<Arc<tracepilot_core::SessionSummary>>,
    /// Pre-counted incident totals for `get_session_detail` (outer `None` = not
    /// yet computed; inner `None` = session has no events).
    pub incident_totals: Option<Option<IncidentTotals>>,
    pub stamp: SourceStamp,
}

pub(crate) type EventCache = Arc<Mutex<lru::LruCache<String, CachedEvents>>>;

/// Response wrapper for `get_session_turns` — includes file size for
/// frontend freshness tracking.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnsResponse {
    pub turns: Arc<Vec<tracepilot_core::ConversationTurn>>,
    pub events_file_size: u64,
    pub events_file_mtime: Option<i64>,
}

/// Response for `get_session_turn_activity`: when each turn started.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnActivityResponse {
    /// Unix milliseconds, in turn order; `None` for a turn with no timestamp.
    pub turn_starts: Vec<Option<i64>>,
}

/// Response for `get_session_detail`: the session's summary plus the tool
/// that wrote it, so views can tell sources apart without the session list.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetailResponse {
    pub source: tracepilot_core::provider::SessionSource,
    /// The folder holding the session's files, as its provider locates them;
    /// the header's Open Folder opens it. The OS opener re-validates the path
    /// against its allowed roots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Every incident in the session's events, counted as the index counts
    /// the session's totals. Absent when the events couldn't be loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incident_totals: Option<IncidentTotals>,
    #[serde(flatten)]
    pub summary: tracepilot_core::SessionSummary,
}

/// A session's incident totals. The index keeps a row for every error but at
/// most 100 warning, compaction and truncation rows, so a long session's
/// `get_session_incidents` list undercounts those kinds; these don't.
#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IncidentTotals {
    /// Errors, rate limits included (as `sessions.error_count`).
    pub errors: usize,
    pub rate_limits: usize,
    pub warnings: usize,
    pub compactions: usize,
    pub truncations: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextTimelineResponse {
    pub timeline: tracepilot_core::context_window::ContextTimeline,
    pub events_file_size: u64,
    pub events_file_mtime: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCacheResponse {
    pub timeline: tracepilot_core::prompt_cache::PromptCacheTimeline,
    pub events_file_size: u64,
    pub events_file_mtime: Option<i64>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FreshnessResponse {
    pub events_file_size: u64,
    pub events_file_mtime: Option<i64>,
    /// Opaque; changes whenever any file the session reads changes.
    pub source_version: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultItem {
    pub id: i64,
    pub session_id: SessionId,
    pub content_type: String,
    pub turn_number: Option<i64>,
    pub event_index: Option<i64>,
    pub timestamp_unix: Option<i64>,
    pub tool_name: Option<String>,
    pub snippet: Option<String>,
    pub metadata_json: Option<String>,
    pub session_summary: Option<String>,
    pub session_repository: Option<String>,
    pub session_branch: Option<String>,
    pub session_updated_at: Option<String>,
    /// Which tool wrote the session.
    pub source: tracepilot_core::provider::SessionSource,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultsResponse {
    pub results: Vec<SearchResultItem>,
    pub total_count: i64,
    pub has_more: bool,
    pub query: String,
    pub latency_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFacetsResponse {
    pub by_content_type: Vec<(String, i64)>,
    pub by_repository: Vec<(String, i64)>,
    pub by_tool_name: Vec<(String, i64)>,
    pub total_matches: i64,
    pub session_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchStatsResponse {
    pub total_rows: i64,
    pub indexed_sessions: i64,
    pub total_sessions: i64,
    pub content_type_counts: Vec<(String, i64)>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionListItem {
    pub id: SessionId,
    /// Which tool wrote the session.
    pub source: tracepilot_core::provider::SessionSource,
    /// Provider usage does not establish that a session ended or that all
    /// calls were persisted. Absent for Copilot to preserve its wire output.
    // Flattening None omits the key. The pinned command exporter cannot
    // validate skip_serializing_if on a command result (unified serde mode).
    #[serde(default, flatten)]
    pub metrics_status: Option<ProviderMetricsStatus>,
    pub summary: Option<String>,
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub cwd: Option<String>,
    pub host_type: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub event_count: Option<usize>,
    pub turn_count: Option<usize>,
    pub current_model: Option<String>,
    pub copilot_version: Option<String>,
    /// Whether a live process owns this session (Copilot: an `inuse.*.lock`
    /// file; Claude Code: a verified `sessions/<pid>.json`).
    pub is_running: bool,
    /// What the running process is doing, when its source records it. Absent
    /// for Copilot to preserve its wire output.
    #[serde(default, flatten)]
    pub run_state: Option<ProviderRunState>,
    // Incident counts (populated from index DB; None in fallback disk-scan path)
    pub error_count: Option<usize>,
    pub rate_limit_count: Option<usize>,
    pub compaction_count: Option<usize>,
    pub truncation_count: Option<usize>,
    /// The pull requests the session is linked to. None when it has none or
    /// the list came from the disk-scan fallback.
    pub linked_pull_requests: Option<LinkedPullRequests>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMetricsStatus {
    #[specta(optional)]
    pub metrics_partial: bool,
}

#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRunState {
    #[specta(optional)]
    pub run_status: tracepilot_core::provider::RunStatus,
}

/// Compact liveness entry for a currently running session.
#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunningSessionState {
    pub id: SessionId,
    #[serde(default, flatten)]
    pub run_state: Option<ProviderRunState>,
}

/// Payload emitted with `INDEXING_FINISHED` so views can skip redundant
/// cache invalidations and refetches when an incremental pass changed nothing.
#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IndexingFinishedPayload {
    pub changed: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIncidentItem {
    pub event_type: String,
    pub source_event_type: String,
    pub timestamp: Option<String>,
    pub severity: String,
    pub summary: String,
    pub detail_json: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsResponse {
    pub events: Vec<EventItem>,
    pub total_count: usize,
    pub has_more: bool,
    pub all_event_types: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventItem {
    /// 0-based position among all the session's events, whatever the filter.
    pub index: usize,
    pub event_type: String,
    pub timestamp: Option<String>,
    pub id: Option<String>,
    pub parent_id: Option<String>,
    pub data: serde_json::Value,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodosResponse {
    pub todos: Vec<tracepilot_core::parsing::session_db::TodoItem>,
    pub deps: Vec<tracepilot_core::parsing::session_db::TodoDep>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ValidateSessionDirResult {
    pub valid: bool,
    pub session_count: usize,
    pub error: Option<String>,
    /// Nothing exists at the path, as when the source's tool is not installed.
    pub missing: bool,
}

#[derive(Debug, Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_url: Option<String>,
    pub published_at: Option<String>,
    pub release_notes: Option<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitInfo {
    pub commit_hash: Option<String>,
    pub branch: Option<String>,
}

/// Progress through one source's sessions.
#[derive(Debug, Clone, Copy, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SourceProgressPayload {
    pub source: tracepilot_core::provider::SessionSource,
    pub current: usize,
    pub total: usize,
}

impl From<tracepilot_indexer::SourceProgress> for SourceProgressPayload {
    fn from(progress: tracepilot_indexer::SourceProgress) -> Self {
        Self {
            source: progress.source,
            current: progress.current,
            total: progress.total,
        }
    }
}

/// Enriched indexing progress payload emitted via Tauri events.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IndexingProgressPayload {
    /// Sessions processed across every source.
    pub current: usize,
    pub total: usize,
    /// The source being indexed; `None` before the first one starts.
    pub source: Option<SourceProgressPayload>,
    /// Per-session info (None if this session was skipped or failed).
    pub session_repo: Option<String>,
    pub session_branch: Option<String>,
    pub session_model: Option<String>,
    pub session_tokens: u64,
    pub session_events: usize,
    pub session_turns: usize,
    /// Running totals across all indexed sessions so far.
    pub total_tokens: u64,
    pub total_events: u64,
    pub total_repos: usize,
}

// ── Export / Import DTOs ────────────────────────────────────────────

/// Result returned to the frontend after a successful export.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSessionsResult {
    /// Number of sessions included in the export.
    pub sessions_exported: usize,
    /// Filesystem path where the export was written.
    pub file_path: String,
    /// Size of the output file in bytes.
    pub file_size_bytes: u64,
    /// ISO-8601 timestamp of the export.
    pub exported_at: String,
}

/// Preview content returned for the live preview panel.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPreviewResult {
    /// Rendered content (JSON or Markdown).
    pub content: String,
    /// Format that was rendered.
    pub format: String,
    /// Estimated total output size in bytes.
    pub estimated_size_bytes: usize,
    /// Number of sections included.
    pub section_count: usize,
}

/// Info about which sections have data in a given session.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSectionsInfo {
    pub session_id: SessionId,
    pub has_conversation: bool,
    pub has_events: bool,
    pub has_todos: bool,
    pub has_plan: bool,
    pub has_checkpoints: bool,
    pub has_metrics: bool,
    pub has_incidents: bool,
    pub has_rewind_snapshots: bool,
    pub has_custom_tables: bool,
    pub event_count: Option<usize>,
    pub turn_count: Option<usize>,
}

/// Result of an import preview — shows what would be imported.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewResult {
    /// Whether the archive is valid for import.
    pub valid: bool,
    /// Validation issues (errors and warnings).
    pub issues: Vec<ImportIssue>,
    /// Sessions found in the archive.
    pub sessions: Vec<ImportSessionPreview>,
    /// Schema version of the archive.
    pub schema_version: String,
    /// Whether the archive needs migration.
    pub needs_migration: bool,
}

/// A single validation issue found during import preview.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportIssue {
    pub severity: String,
    pub message: String,
}

impl From<tracepilot_export::import::ValidationIssue> for ImportIssue {
    fn from(issue: tracepilot_export::import::ValidationIssue) -> Self {
        Self {
            severity: match issue.severity {
                tracepilot_export::import::IssueSeverity::Error => "error".into(),
                tracepilot_export::import::IssueSeverity::Warning => "warning".into(),
            },
            message: issue.message,
        }
    }
}

/// Summary of a session found in an import archive.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSessionPreview {
    pub id: String,
    pub summary: Option<String>,
    pub repository: Option<String>,
    pub created_at: Option<String>,
    pub section_count: usize,
    pub already_exists: bool,
}

/// Result returned to the frontend after import.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSessionsResult {
    pub imported_count: usize,
    pub skipped_count: usize,
    pub warnings: Vec<String>,
}
