//! Config readers and `SessionListItem` constructors.

use crate::config::{SharedConfig, TracePilotConfig};
use crate::error::CmdResult;
use crate::providers::registry_for;
use crate::types::{
    LinkedPullRequestSummary, LinkedPullRequests, ProviderRunState, PullRequestRef,
    PullRequestState, RunningSessionState, SessionListItem,
};
use std::path::{Path, PathBuf};
use tracepilot_core::SessionId;
use tracepilot_core::provider::{
    Liveness, ProviderRegistry, SessionLocator, SessionRole, SessionSource,
};
use tracepilot_indexer::index_db::IndexedSession;

/// Read config from shared state, falling back to defaults.
pub(crate) fn read_config(state: &SharedConfig) -> TracePilotConfig {
    match state.read() {
        Ok(guard) => guard.clone().unwrap_or_default(),
        Err(poisoned) => {
            tracing::error!("Config RwLock poisoned — recovering inner value");
            poisoned.into_inner().clone().unwrap_or_default()
        }
    }
}

pub(crate) fn summary_to_list_item(
    summary: tracepilot_core::SessionSummary,
    session_path: &Path,
) -> SessionListItem {
    // The disk-scan fallback lists Copilot sessions only, whose liveness is
    // this lock-file check.
    let is_running = tracepilot_core::session::discovery::has_lock_file(session_path);
    SessionListItem {
        id: SessionId::from_validated(summary.id),
        // The disk-scan fallback only discovers Copilot sessions.
        source: tracepilot_core::provider::SessionSource::Copilot,
        metrics_status: None,
        summary: summary.summary,
        repository: summary.repository,
        branch: summary.branch,
        cwd: summary.cwd,
        host_type: summary.host_type,
        created_at: summary.created_at.map(|d| d.to_rfc3339()),
        updated_at: summary.updated_at.map(|d| d.to_rfc3339()),
        event_count: summary.event_count,
        turn_count: summary.turn_count,
        current_model: summary.current_model.or_else(|| {
            summary
                .shutdown_metrics
                .as_ref()
                .and_then(|metrics| metrics.current_model.clone())
        }),
        copilot_version: None,
        is_running,
        run_state: None,
        error_count: None,
        rate_limit_count: None,
        compaction_count: None,
        truncation_count: None,
        linked_pull_requests: None,
    }
}

pub(crate) fn load_summary_list_item(session_path: &Path) -> CmdResult<SessionListItem> {
    let summary = tracepilot_core::summary::load_session_summary(session_path)?;
    Ok(summary_to_list_item(summary, session_path))
}

fn maybe_i64_to_usize(value: Option<i64>) -> Option<usize> {
    value.and_then(|v| usize::try_from(v).ok())
}

/// List items for index rows. Each row's running state comes from its
/// source's provider, asked once for all of that source's rows; a row whose
/// source is not enabled is not running.
pub(crate) fn indexed_sessions_to_list_items(
    config: &TracePilotConfig,
    sessions: Vec<IndexedSession>,
) -> Vec<SessionListItem> {
    let liveness = indexed_liveness(&registry_for(config), &sessions);
    sessions
        .into_iter()
        .zip(liveness)
        .map(|(session, liveness)| indexed_session_to_list_item(session, liveness))
        .collect()
}

/// Return only the currently running sessions for lightweight liveness polling.
pub(crate) fn running_sessions_for_targets(
    config: &TracePilotConfig,
    targets: Vec<(SessionId, SessionSource, PathBuf)>,
) -> Vec<RunningSessionState> {
    running_sessions_with_registry(&registry_for(config), targets)
}

fn running_sessions_with_registry(
    registry: &ProviderRegistry,
    targets: Vec<(SessionId, SessionSource, PathBuf)>,
) -> Vec<RunningSessionState> {
    let mut running = Vec::new();
    for provider in registry.providers() {
        let locators: Vec<SessionLocator> = targets
            .iter()
            .filter(|(_, source, _)| *source == provider.source())
            .map(|(id, source, path)| SessionLocator {
                source: *source,
                id: id.clone(),
                primary_path: path.clone(),
                parent_id: None,
                role: SessionRole::Primary,
                source_bytes_hint: 0,
            })
            .collect();
        if locators.is_empty() {
            continue;
        }
        let states = provider.liveness_many(&locators);
        for (locator, state) in locators.into_iter().zip(states) {
            if let Liveness::Running { status, .. } = state {
                running.push(RunningSessionState {
                    id: locator.id,
                    run_state: status.map(|run_status| ProviderRunState { run_status }),
                });
            }
        }
    }
    running
}

fn indexed_liveness(registry: &ProviderRegistry, sessions: &[IndexedSession]) -> Vec<Liveness> {
    let mut liveness = vec![Liveness::Idle; sessions.len()];
    for provider in registry.providers() {
        let (rows, locators): (Vec<usize>, Vec<SessionLocator>) = sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| session.source == provider.source())
            .map(|(row, session)| (row, row_locator(session)))
            .unzip();
        if rows.is_empty() {
            continue;
        }
        for (row, state) in rows.into_iter().zip(provider.liveness_many(&locators)) {
            liveness[row] = state;
        }
    }
    liveness
}

/// The locator an index row names. Liveness needs only its source, id and
/// path; the path is the one the list read before providers existed.
fn row_locator(session: &IndexedSession) -> SessionLocator {
    SessionLocator {
        source: session.source,
        id: SessionId::from_validated(session.id.clone()),
        primary_path: PathBuf::from(&session.path),
        parent_id: None,
        role: SessionRole::Primary,
        source_bytes_hint: 0,
    }
}

fn indexed_session_to_list_item(session: IndexedSession, liveness: Liveness) -> SessionListItem {
    let (is_running, run_state) = match liveness {
        Liveness::Running { status, .. } => (
            true,
            status.map(|run_status| ProviderRunState { run_status }),
        ),
        Liveness::Idle | Liveness::Unknown => (false, None),
    };
    SessionListItem {
        id: SessionId::from_validated(session.id),
        source: session.source,
        metrics_status: session
            .metrics_partial
            .map(|metrics_partial| crate::types::ProviderMetricsStatus { metrics_partial }),
        summary: session.summary,
        repository: session.repository,
        branch: session.branch,
        cwd: session.cwd,
        host_type: session.host_type,
        created_at: session.created_at,
        updated_at: session.updated_at,
        event_count: maybe_i64_to_usize(session.event_count),
        turn_count: maybe_i64_to_usize(session.turn_count),
        current_model: session.current_model,
        copilot_version: session.copilot_version,
        is_running,
        run_state,
        error_count: maybe_i64_to_usize(session.error_count),
        rate_limit_count: maybe_i64_to_usize(session.rate_limit_count),
        compaction_count: maybe_i64_to_usize(session.compaction_count),
        truncation_count: maybe_i64_to_usize(session.truncation_count),
        linked_pull_requests: session.primary_pr.map(|primary| LinkedPullRequests {
            count: u32::try_from(session.linked_pr_count)
                .unwrap_or(u32::MAX)
                .max(1),
            primary: PullRequestRef {
                url: primary.key.url(),
                host: primary.key.host,
                owner: primary.key.owner,
                repo: primary.key.repo,
                number: primary.key.number,
                state: primary
                    .state
                    .as_deref()
                    .and_then(|state| PullRequestState::from_stored(state, false)),
            },
            pull_requests: session
                .pull_requests
                .into_iter()
                .map(|pr| LinkedPullRequestSummary {
                    owner: pr.owner,
                    repo: pr.repo,
                    number: pr.number,
                    title: pr.title,
                })
                .collect(),
        }),
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
