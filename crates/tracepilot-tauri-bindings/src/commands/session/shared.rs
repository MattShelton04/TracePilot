//! Internal helpers shared across the session command submodules.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tracepilot_core::SessionSummary;
use tracepilot_core::parsing::events::TypedEvent;
use tracepilot_core::paths::SessionPaths;
use tracepilot_core::provider::{ResolvedSession, SessionSource};

use crate::error::BindingsError;
use crate::types::{CachedEvents, EventCache, IncidentTotals, SourceStamp};

use super::detail::count_incidents;

pub(super) fn system_time_to_unix_millis(time: Option<SystemTime>) -> Option<i64> {
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
}

/// The session's current source state, read before loading. Blocking.
///
/// When the provider cannot fingerprint the session (for example, a stat
/// error on a side file), the stamp falls back to the event log alone, as
/// the freshness checks did before fingerprints, instead of failing.
pub(super) fn source_stamp(session: &ResolvedSession) -> Result<SourceStamp, BindingsError> {
    let fingerprint = match session.provider.fingerprint(&session.locator) {
        Ok(fingerprint) => fingerprint,
        Err(error) => {
            tracing::warn!(%error, "Session fingerprint failed; stamping from the event log");
            return Ok(event_log_stamp(session));
        }
    };
    let present = fingerprint
        .files
        .iter()
        .filter_map(|(path, file)| Some((path, file.as_ref()?)));
    let (events_file_size, events_file_mtime) = if session.locator.source == SessionSource::Copilot
    {
        // Copilot's legacy fields describe `events.jsonl` alone, as before.
        let events = SessionPaths::from_root(&session.locator.primary_path).events_jsonl();
        present
            .filter(|(path, _)| **path == events)
            .map(|(_, file)| (file.size, Some(file.modified)))
            .next()
            .unwrap_or((0, None))
    } else {
        present.fold((0, None), |(size, latest), (_, file)| {
            (size + file.size, latest.max(Some(file.modified)))
        })
    };
    Ok(SourceStamp {
        version: fingerprint.source_version(),
        events_file_size,
        events_file_mtime,
    })
}

/// A stamp from the event log's metadata only. Its version never equals a
/// fingerprint's `source_version`, so switching between the two misses the
/// cache once rather than serving stale entries.
fn event_log_stamp(session: &ResolvedSession) -> SourceStamp {
    let path = if session.locator.source == SessionSource::Copilot {
        SessionPaths::from_root(&session.locator.primary_path).events_jsonl()
    } else {
        session.locator.primary_path.clone()
    };
    let metadata = std::fs::metadata(path).ok();
    let size = metadata.as_ref().map_or(0, |m| m.len());
    let modified = metadata.and_then(|m| m.modified().ok());
    let nanos = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    SourceStamp {
        version: format!("stat:{size}:{nanos:?}"),
        events_file_size: size,
        events_file_mtime: modified,
    }
}

/// The session's events, from the cache while its `source_version` is
/// unchanged. Blocking.
pub(super) fn load_cached_typed_events(
    cache: &EventCache,
    session: &ResolvedSession,
) -> Result<(Arc<Vec<TypedEvent>>, SourceStamp), BindingsError> {
    let entry = load_cached(cache, session, Payload::Typed)?;
    Ok((entry.events, entry.stamp))
}

/// Promote a compact entry on the first Raw Events request. Pagination and
/// filtering then share the full events until the session changes or is evicted.
pub(super) fn load_cached_raw_events(
    cache: &EventCache,
    session: &ResolvedSession,
) -> Result<Arc<Vec<TypedEvent>>, BindingsError> {
    Ok(load_cached(cache, session, Payload::Raw)?.events)
}

/// The session's display summary, cached per `source_version` across all
/// sources (including Copilot, populated lazily on first detail/summary read).
/// Blocking.
pub(super) fn load_cached_summary(
    cache: &EventCache,
    session: &ResolvedSession,
) -> Result<SessionSummary, BindingsError> {
    Ok(load_cached_detail(cache, session)?.0)
}

/// The session's display summary and incident totals from one cache lookup,
/// lazily computing and caching both on the `CachedEvents` entry so repeat
/// `get_session_detail` calls avoid re-reconstructing turns and re-scanning
/// events. Blocking.
pub(super) fn load_cached_detail(
    cache: &EventCache,
    session: &ResolvedSession,
) -> Result<(SessionSummary, Option<IncidentTotals>), BindingsError> {
    let CachedEvents {
        events,
        summary,
        incident_totals,
        stamp,
        ..
    } = load_cached(cache, session, Payload::Typed)?;
    let (summary_arc, computed_summary) = match summary {
        Some(summary) => (summary, false),
        None => (
            Arc::new(
                session
                    .provider
                    .summary_from_events(&session.locator, &events)?,
            ),
            true,
        ),
    };
    let (incidents, computed_incidents) = match incident_totals {
        Some(totals) => (totals, false),
        None => (count_incidents(&events), true),
    };
    if (computed_summary || computed_incidents)
        && let Ok(mut lru) = cache.lock()
        && let Some(entry) = lru.get_mut(session.locator.id.as_str())
        && entry.stamp.version == stamp.version
    {
        if entry.summary.is_none() {
            entry.summary = Some(Arc::clone(&summary_arc));
        }
        if entry.incident_totals.is_none() {
            entry.incident_totals = Some(incidents.clone());
        }
    }
    let mut summary = SessionSummary::clone(&summary_arc);
    // Copilot fingerprints cover the transcript and workspace, not side files.
    if !computed_summary && session.locator.source == SessionSource::Copilot {
        tracepilot_core::summary::apply_artifact_flags(&mut summary, &session.locator.primary_path);
    }
    Ok((summary, incidents))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Payload {
    Typed,
    Raw,
}

fn load_cached(
    cache: &EventCache,
    session: &ResolvedSession,
    payload: Payload,
) -> Result<CachedEvents, BindingsError> {
    let session_id = session.locator.id.as_str();
    let hit = |stamp: &SourceStamp| {
        let mut lru = cache.lock().ok()?;
        lru.get(session_id)
            .filter(|cached| {
                cached.stamp.version == stamp.version
                    && (payload == Payload::Typed || cached.has_raw_data)
            })
            .cloned()
    };
    if let Some(entry) = hit(&source_stamp(session)?) {
        return Ok(entry);
    }
    let parse_lock = session_parse_lock(session_id);
    let _parsing = parse_lock.lock().unwrap_or_else(|p| p.into_inner());
    // The transcript may have changed while another request was parsing.
    let stamp = source_stamp(session)?;
    if let Some(entry) = hit(&stamp) {
        return Ok(entry);
    }

    let (events, summary) = load_display(session, payload)?;
    let mut entry = CachedEvents {
        events: Arc::new(events),
        summary: summary.map(Arc::new),
        incident_totals: None,
        stamp,
        has_raw_data: payload == Payload::Raw || session.locator.source != SessionSource::Copilot,
    };
    if let Ok(mut lru) = cache.lock() {
        if let Some(old) = lru.peek(session_id)
            && old.stamp.version == entry.stamp.version
        {
            entry.summary = old.summary.clone();
            entry.incident_totals = old.incident_totals.clone();
        }
        lru.put(session_id.to_string(), entry.clone());
    } else {
        tracing::warn!("Event cache Mutex poisoned — skipping cache write");
    }
    Ok(entry)
}

/// Copilot can defer summary generation and retain compact data until the
/// inspector needs raw events. Other providers derive both in one snapshot.
fn load_display(
    session: &ResolvedSession,
    payload: Payload,
) -> Result<(Vec<TypedEvent>, Option<SessionSummary>), BindingsError> {
    // Some sessions exist in the index but have no event log yet — e.g. a
    // freshly-created session, or one whose log was cleaned up. Providers
    // return `Ok(None)` for that case so best-effort callers (prefetch,
    // shutdown metrics) don't surface noise as "Failed to open" errors.
    if session.locator.source == SessionSource::Copilot {
        if payload == Payload::Raw {
            let events = session.provider.load_events(&session.locator, &|| false)?;
            return Ok((events.unwrap_or_default(), None));
        }
        let events_path = SessionPaths::from_root(&session.locator.primary_path).events_jsonl();
        if !events_path.is_file() {
            return Ok((Vec::new(), None));
        }
        let parsed = tracepilot_core::parsing::events::parse_typed_events_compact(&events_path)?;
        return Ok((parsed.events, None));
    }
    let snapshot = session
        .provider
        .load_snapshot(&session.locator, false, &|| false)?;
    Ok((snapshot.events.unwrap_or_default(), Some(snapshot.summary)))
}

type SessionLockMap = LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>>;

/// Per-session parse locks. Entries are removed once no caller holds them,
/// so the map only contains sessions that are being parsed right now.
static PARSE_LOCKS: SessionLockMap = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Per-session turn reconstruction locks so concurrent `get_session_turns`
/// and `get_session_turn_activity` calls reconstruct turns once.
static TURN_LOCKS: SessionLockMap = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct SessionKeyedLock {
    map: &'static SessionLockMap,
    session_id: String,
    lock: Arc<Mutex<()>>,
}

impl std::ops::Deref for SessionKeyedLock {
    type Target = Mutex<()>;
    fn deref(&self) -> &Mutex<()> {
        &self.lock
    }
}

impl Drop for SessionKeyedLock {
    fn drop(&mut self) {
        let mut locks = self.map.lock().unwrap_or_else(|p| p.into_inner());
        // Two references remain when this is the last user: ours and the map's.
        if Arc::strong_count(&self.lock) <= 2 {
            locks.remove(&self.session_id);
        }
    }
}

fn acquire_keyed_lock(map: &'static SessionLockMap, session_id: &str) -> SessionKeyedLock {
    let mut locks = map.lock().unwrap_or_else(|p| p.into_inner());
    let lock = Arc::clone(locks.entry(session_id.to_string()).or_default());
    SessionKeyedLock {
        map,
        session_id: session_id.to_string(),
        lock,
    }
}

fn session_parse_lock(session_id: &str) -> SessionKeyedLock {
    acquire_keyed_lock(&PARSE_LOCKS, session_id)
}

pub(super) fn session_turn_lock(session_id: &str) -> SessionKeyedLock {
    acquire_keyed_lock(&TURN_LOCKS, session_id)
}

#[cfg(test)]
mod parse_lock_tests {
    use super::*;

    #[test]
    fn parse_lock_is_shared_while_held_and_released_after() {
        let a = session_parse_lock("s-parse-lock-test");
        let b = session_parse_lock("s-parse-lock-test");
        assert!(Arc::ptr_eq(&a.lock, &b.lock));
        drop(a);
        assert!(
            PARSE_LOCKS
                .lock()
                .unwrap()
                .contains_key("s-parse-lock-test")
        );
        drop(b);
        assert!(
            !PARSE_LOCKS
                .lock()
                .unwrap()
                .contains_key("s-parse-lock-test")
        );
    }
}
