//! `get_session_turns` — turn reconstruction with LRU cache — and
//! `get_session_turn_activity`, the turns' start times read from that cache.

use std::sync::Arc;

use tracepilot_core::ConversationTurn;
use tracepilot_core::provider::ResolvedSession;

use crate::config::SharedConfig;
use crate::error::{BindingsError, CmdResult};
use crate::helpers::with_session_locator;
use crate::types::{
    CachedTurns, EventCache, SourceStamp, TurnActivityResponse, TurnCache, TurnsResponse,
};

use super::shared::{
    load_cached_typed_events, session_turn_lock, source_stamp, system_time_to_unix_millis,
};

/// Each turn's start in Unix milliseconds, `None` when the turn has no timestamp.
fn turn_starts(turns: &[ConversationTurn]) -> Vec<Option<i64>> {
    turns
        .iter()
        .map(|turn| turn.timestamp.map(|t| t.timestamp_millis()))
        .collect()
}

/// Returns the session's IPC-prepared turns as an `Arc` from the LRU cache
/// while the source version is unchanged. Uses a per-session single-flight lock
/// so concurrent `get_session_turns` and `get_session_turn_activity` calls
/// reconstruct turns once instead of twice, and cache hits avoid both cloning
/// `Vec<ConversationTurn>` and re-running `prepare_turns_for_ipc`.
pub(super) fn load_cached_turns(
    session: &ResolvedSession,
    cache: &TurnCache,
    event_cache: &EventCache,
) -> Result<(Arc<Vec<ConversationTurn>>, SourceStamp), BindingsError> {
    let session_id = session.locator.id.as_str();
    let stamp = source_stamp(session)?;
    let hit = |lru: &mut lru::LruCache<String, CachedTurns>| {
        lru.get(session_id)
            .filter(|cached| cached.stamp.version == stamp.version)
            .map(|cached| Arc::clone(&cached.turns))
    };

    match cache.lock() {
        Ok(mut lru) => {
            if let Some(turns) = hit(&mut lru) {
                return Ok((turns, stamp));
            }
        }
        Err(_) => {
            tracing::warn!("Turn cache Mutex poisoned — skipping cache read");
            let (events, stamp) = load_cached_typed_events(event_cache, session)?;
            let mut turns = tracepilot_core::turns::reconstruct_turns(events.as_ref());
            tracepilot_core::turns::prepare_turns_for_ipc(&mut turns);
            return Ok((Arc::new(turns), stamp));
        }
    }

    let turn_lock = session_turn_lock(session_id);
    let _reconstructing = turn_lock.lock().unwrap_or_else(|p| p.into_inner());
    if let Ok(mut lru) = cache.lock()
        && let Some(turns) = hit(&mut lru)
    {
        return Ok((turns, stamp));
    }

    // Cache miss or stale — reconstruct and prepare for IPC once.
    let (events, stamp) = load_cached_typed_events(event_cache, session)?;
    let mut turns = tracepilot_core::turns::reconstruct_turns(events.as_ref());
    tracepilot_core::turns::prepare_turns_for_ipc(&mut turns);
    let turns = Arc::new(turns);

    if let Ok(mut lru) = cache.lock() {
        lru.put(
            session_id.to_string(),
            CachedTurns {
                turns: Arc::clone(&turns),
                stamp: stamp.clone(),
            },
        );
    }
    Ok((turns, stamp))
}

#[tauri::command]
#[tracing::instrument(skip_all, fields(%session_id))]
pub async fn get_session_turns(
    state: tauri::State<'_, SharedConfig>,
    cache: tauri::State<'_, TurnCache>,
    event_cache: tauri::State<'_, EventCache>,
    session_id: String,
) -> CmdResult<TurnsResponse> {
    let sid = crate::validators::validate_session_id(&session_id)?;
    let cache = cache.inner().clone();
    let event_cache = event_cache.inner().clone();

    with_session_locator(&state, sid, move |session| {
        let (turns, stamp) = load_cached_turns(&session, &cache, &event_cache)?;
        Ok(TurnsResponse {
            turns,
            events_file_size: stamp.events_file_size,
            events_file_mtime: system_time_to_unix_millis(stamp.events_file_mtime),
        })
    })
    .await
}

/// The start time of every turn, for the overview's activity chart. Shares
/// the turn cache with `get_session_turns`, so it never ships turn content.
#[tauri::command]
#[tracing::instrument(skip_all, fields(%session_id))]
pub async fn get_session_turn_activity(
    state: tauri::State<'_, SharedConfig>,
    cache: tauri::State<'_, TurnCache>,
    event_cache: tauri::State<'_, EventCache>,
    session_id: String,
) -> CmdResult<TurnActivityResponse> {
    let sid = crate::validators::validate_session_id(&session_id)?;
    let cache = cache.inner().clone();
    let event_cache = event_cache.inner().clone();

    with_session_locator(&state, sid, move |session| {
        let (turns, _) = load_cached_turns(&session, &cache, &event_cache)?;
        Ok(TurnActivityResponse {
            turn_starts: turn_starts(&turns),
        })
    })
    .await
}
