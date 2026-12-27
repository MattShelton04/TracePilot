//! `list_sessions` command — index-DB fast path with filesystem fallback.

use crate::blocking_cmd;
use crate::commands::search::ensure_index_ready;
use crate::concurrency::IndexingSemaphores;
use crate::config::SharedConfig;
use crate::error::{BindingsError, CmdResult};
use crate::helpers::{
    indexed_sessions_to_list_items, load_summary_list_item, read_config,
    running_sessions_for_targets,
};
use crate::types::{RunningSessionState, SessionListItem};
use std::sync::Arc;

/// Lightweight liveness poll returning only currently running sessions.
///
/// Avoids transferring the entire multi-megabyte session list on idle
/// auto-refresh ticks when no session files changed on disk.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all)]
pub async fn get_running_sessions(
    state: tauri::State<'_, SharedConfig>,
) -> CmdResult<Vec<RunningSessionState>> {
    let cfg = read_config(&state);
    let index_path = cfg.index_db_path();

    blocking_cmd!({
        if !index_path.exists() {
            return Ok(Vec::new());
        }
        let db = crate::helpers::open_pooled_readonly(&index_path)?;
        let targets = db.list_session_liveness_targets()?;
        Ok::<_, BindingsError>(running_sessions_for_targets(&cfg, targets))
    })
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all)]
pub async fn list_sessions(
    state: tauri::State<'_, SharedConfig>,
    gates: tauri::State<'_, Arc<IndexingSemaphores>>,
    app: tauri::AppHandle,
    limit: Option<u32>,
    repo: Option<String>,
    branch: Option<String>,
    hide_empty: Option<bool>,
) -> CmdResult<Vec<SessionListItem>> {
    // Build the index on first use (shared with any concurrent reader) instead
    // of parsing every session's full event log for a one-off list.
    let index_ready = ensure_index_ready(&state, gates.inner(), &app).await;
    // Whole-corpus scans only run when the index cannot be used; serialise them.
    let _scan = if index_ready {
        None
    } else {
        Some(gates.acquire_disk_scan().await)
    };

    let cfg = read_config(&state);
    let index_path = cfg.index_db_path();
    let session_state_dir = cfg.session_state_dir();

    blocking_cmd!({
        // Fast path: query the index DB (single SQLite read, no per-session I/O)
        if index_path.exists() {
            let db = crate::helpers::open_pooled_readonly(&index_path)?;

            // Check if index has any sessions; if empty, fall through to disk scan
            let count = db.session_count().unwrap_or(0);
            if count > 0 {
                let indexed = db.list_sessions_filtered(
                    limit.map(|l| l as usize),
                    repo.as_deref(),
                    branch.as_deref(),
                    hide_empty.unwrap_or(false),
                )?;

                return Ok(indexed_sessions_to_list_items(&cfg, indexed));
            }
        }

        // Fallback: full disk scan (used when index is empty or missing)
        let sessions = tracepilot_core::session::discovery::discover_sessions(&session_state_dir)?;

        let mut items = Vec::new();
        let should_hide_empty = hide_empty.unwrap_or(false);
        for session in sessions {
            let item = match load_summary_list_item(&session.path) {
                Ok(item) => item,
                Err(_) => continue,
            };

            if repo
                .as_ref()
                .is_some_and(|value| item.repository.as_deref() != Some(value.as_str()))
            {
                continue;
            }
            if branch
                .as_ref()
                .is_some_and(|value| item.branch.as_deref() != Some(value.as_str()))
            {
                continue;
            }
            if should_hide_empty && item.turn_count.unwrap_or(0) == 0 {
                continue;
            }

            items.push(item);
        }

        items.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });

        if let Some(limit) = limit {
            items.truncate(limit as usize);
        }

        Ok::<_, BindingsError>(items)
    })
}
