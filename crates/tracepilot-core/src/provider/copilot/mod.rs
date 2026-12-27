//! The Copilot CLI provider: a thin wrapper over the existing loaders.
//!
//! Behaviour is identical to calling those loaders directly; the parity
//! tests in `tests.rs` and the golden snapshots guard that.

mod drift;
mod run_status;

use std::path::{Path, PathBuf};

use crate::error::{Result, TracePilotError};
use crate::ids::SessionId;
use crate::models::session_summary::SessionSummary;
use crate::parsing::checkpoints::parse_checkpoints;
use crate::parsing::events::{TypedEvent, load_event_snapshot, parse_typed_events_if_exists};
use crate::parsing::rewind_snapshots::parse_rewind_index;
use crate::parsing::session_db::{read_todo_deps, read_todos};
use crate::parsing::snapshot::{FileFingerprint, check_cancelled};
use crate::paths::SessionPaths;
use crate::session::discovery::{
    discover_session_directories, has_lock_file, resolve_session_path_direct,
};
use crate::summary::{
    SessionFingerprint, SessionLoadResult, load_session_snapshot, load_session_summary_from_events,
    load_session_summary_with_events,
};

use super::{
    Liveness, PlanArtifact, ProviderEvents, ProviderSnapshot, ResumeLaunch, SessionArtifacts,
    SessionLocator, SessionProvider, SessionRole, SessionSource, SourceCapabilities,
    SourceFingerprint, TodoList,
};

pub(super) const CAPABILITIES: SourceCapabilities = SourceCapabilities {
    can_resume: true,
    can_resume_in_terminal: true,
    can_launch: true,
    can_steer: true,
    has_aic: true,
    has_premium_requests: true,
    has_context_breakdown: true,
    has_todos: true,
    has_checkpoints: true,
    has_plan: true,
    has_explorer: true,
    has_hidden_roles: false,
    has_file_history: false,
    has_rewind_snapshots: true,
    has_custom_tables: true,
    has_exit_metrics: true,
};

/// Sessions under one Copilot `session-state` directory.
pub struct CopilotProvider {
    session_state_dir: PathBuf,
}

impl CopilotProvider {
    pub fn new(session_state_dir: impl Into<PathBuf>) -> Self {
        Self {
            session_state_dir: session_state_dir.into(),
        }
    }

    pub fn session_state_dir(&self) -> &Path {
        &self.session_state_dir
    }

    /// The locator of the session directory `dir`, named by its directory.
    pub fn session_at(dir: impl Into<PathBuf>) -> SessionLocator {
        let dir = dir.into();
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        Self::locator(SessionId::from_validated(name.unwrap_or_default()), dir)
    }

    fn locator(id: SessionId, dir: PathBuf) -> SessionLocator {
        let source_bytes_hint = std::fs::metadata(SessionPaths::from_root(&dir).events_jsonl())
            .map_or(0, |metadata| metadata.len());
        SessionLocator {
            source: SessionSource::Copilot,
            id,
            primary_path: dir,
            parent_id: None,
            role: SessionRole::Primary,
            source_bytes_hint,
        }
    }
}

/// `SessionFingerprint` as a two-entry [`SourceFingerprint`].
pub fn source_fingerprint(
    session_dir: &Path,
    fingerprint: SessionFingerprint,
) -> SourceFingerprint {
    let paths = SessionPaths::from_root(session_dir);
    SourceFingerprint::new(
        vec![
            (paths.workspace_yaml(), fingerprint.workspace),
            (paths.events_jsonl(), fingerprint.events),
        ],
        None,
    )
}

/// The inverse of [`source_fingerprint`]: the stored Copilot form.
fn session_fingerprint(fingerprint: &SourceFingerprint) -> SessionFingerprint {
    let entry = |name: &str| {
        fingerprint
            .files
            .iter()
            .find(|(path, _)| path.file_name().is_some_and(|file| file == name))
            .and_then(|(_, file)| file.clone())
    };
    SessionFingerprint {
        workspace: entry("workspace.yaml"),
        events: entry("events.jsonl"),
    }
}

fn snapshot(load: SessionLoadResult, fingerprint: SourceFingerprint) -> ProviderSnapshot {
    let format =
        drift::format_observations(load.typed_events.as_deref(), load.diagnostics.as_ref());
    ProviderSnapshot {
        summary: load.summary,
        events: load.typed_events,
        turns: load.turns,
        metrics: None,
        diagnostics: load.diagnostics,
        format: Some(format),
        fingerprint,
    }
}

impl SessionProvider for CopilotProvider {
    fn source(&self) -> SessionSource {
        SessionSource::Copilot
    }

    fn capabilities(&self) -> SourceCapabilities {
        CAPABILITIES
    }

    fn discover(&self, is_cancelled: &dyn Fn() -> bool) -> Result<Vec<SessionLocator>> {
        Ok(
            discover_session_directories(&self.session_state_dir, &is_cancelled)?
                .into_iter()
                .map(|session| Self::locator(session.id, session.path))
                .collect(),
        )
    }

    fn fingerprint(&self, session: &SessionLocator) -> Result<SourceFingerprint> {
        let dir = &session.primary_path;
        Ok(source_fingerprint(dir, SessionFingerprint::read(dir)?))
    }

    fn load_snapshot(
        &self,
        session: &SessionLocator,
        strict: bool,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<ProviderSnapshot> {
        let dir = &session.primary_path;
        if strict {
            let (load, fingerprint) = load_session_snapshot(dir, &is_cancelled)?;
            return Ok(snapshot(load, source_fingerprint(dir, fingerprint)));
        }
        check_cancelled(&is_cancelled)?;
        let fingerprint = self.fingerprint(session)?;
        Ok(snapshot(
            load_session_summary_with_events(dir)?,
            fingerprint,
        ))
    }

    /// Events only: search needs neither `workspace.yaml` nor turns.
    fn load_events_strict(
        &self,
        session: &SessionLocator,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<ProviderEvents> {
        let paths = SessionPaths::from_root(&session.primary_path);
        let workspace = FileFingerprint::read(&paths.workspace_yaml())?;
        let snapshot = load_event_snapshot(&paths.events_jsonl(), &is_cancelled)?;
        let fingerprint = SessionFingerprint {
            workspace,
            events: snapshot.fingerprint,
        };
        Ok(ProviderEvents {
            events: snapshot.parsed.map(|parsed| parsed.events),
            fingerprint: source_fingerprint(&session.primary_path, fingerprint),
        })
    }

    /// An absent `session-state` directory has no sessions to list, but it
    /// is not a complete inventory either.
    fn root_exists(&self) -> bool {
        self.session_state_dir.is_dir()
    }

    /// Kept in the `SessionFingerprint` form existing indexes store.
    fn stored_fingerprint(&self, fingerprint: &SourceFingerprint) -> Result<String> {
        Ok(serde_json::to_string(&session_fingerprint(fingerprint))?)
    }

    /// Search content comes from `events.jsonl` alone.
    fn stored_search_fingerprint(&self, fingerprint: &SourceFingerprint) -> Result<String> {
        Ok(serde_json::to_string(
            &session_fingerprint(fingerprint).events,
        )?)
    }

    /// Running while the CLI holds its lock; what it is doing comes from the
    /// newest events ([`run_status`]).
    fn liveness(&self, session: &SessionLocator) -> Liveness {
        if has_lock_file(&session.primary_path) {
            let events = SessionPaths::from_root(&session.primary_path).events_jsonl();
            Liveness::Running {
                pid: None,
                status: run_status::run_status(&events),
            }
        } else {
            Liveness::Idle
        }
    }

    /// Check lock files across threads for large session lists so listing or
    /// polling 1,000+ Copilot sessions stays I/O-parallel without adding a
    /// crate dependency.
    fn liveness_many(&self, sessions: &[SessionLocator]) -> Vec<Liveness> {
        const PARALLEL_THRESHOLD: usize = 32;
        if sessions.len() < PARALLEL_THRESHOLD {
            return sessions.iter().map(|s| self.liveness(s)).collect();
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 8)
            .min(sessions.len());
        if workers <= 1 {
            return sessions.iter().map(|s| self.liveness(s)).collect();
        }
        let chunk_size = sessions.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let handles: Vec<_> = sessions
                .chunks(chunk_size)
                .map(|chunk| {
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|session| self.liveness(session))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut out = Vec::with_capacity(sessions.len());
            for (handle, chunk) in handles.into_iter().zip(sessions.chunks(chunk_size)) {
                match handle.join() {
                    Ok(part) => out.extend(part),
                    Err(_) => out.extend(chunk.iter().map(|s| self.liveness(s))),
                }
            }
            out
        })
    }

    fn artifacts(&self, session: &SessionLocator) -> Result<SessionArtifacts> {
        let dir = &session.primary_path;
        let paths = SessionPaths::from_root(dir);
        let db = paths.session_db();
        let todos = if db.exists() {
            Some(TodoList {
                items: read_todos(&db)?,
                deps: Some(read_todo_deps(&db)?),
            })
        } else {
            None
        };
        let plan = paths.plan_md();
        Ok(SessionArtifacts {
            todos,
            plan: plan.exists().then_some(PlanArtifact::File(plan)),
            checkpoints: parse_checkpoints(dir)?,
            rewind: parse_rewind_index(dir)?,
            file_roots: vec![dir.clone()],
            file_history: None,
        })
    }

    fn root(&self) -> Option<&Path> {
        Some(&self.session_state_dir)
    }

    /// Only `<session-state>/<id>` itself, exactly as [`Self::resolve`]
    /// builds it.
    fn owns(&self, session: &SessionLocator) -> bool {
        session.source == SessionSource::Copilot
            && session.primary_path == self.session_state_dir.join(session.id.as_str())
    }

    fn file_roots(&self, session: &SessionLocator) -> Result<Vec<PathBuf>> {
        Ok(vec![session.primary_path.clone()])
    }

    fn load_events(
        &self,
        session: &SessionLocator,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<TypedEvent>>> {
        check_cancelled(&is_cancelled)?;
        let events = SessionPaths::from_root(&session.primary_path).events_jsonl();
        Ok(parse_typed_events_if_exists(&events)?.map(|parsed| parsed.events))
    }

    fn summary_from_events(
        &self,
        session: &SessionLocator,
        events: &[TypedEvent],
    ) -> Result<SessionSummary> {
        load_session_summary_from_events(&session.primary_path, events)
    }

    /// `--resume <id>` in the directory `workspace.yaml` records, with
    /// `--ui-server` when TracePilot should be able to attach to it.
    fn resume_launch(
        &self,
        session: &SessionLocator,
        live_attach: bool,
    ) -> Result<Option<ResumeLaunch>> {
        if session.role != SessionRole::Primary {
            return Ok(None);
        }
        let workspace = SessionPaths::from_root(&session.primary_path).workspace_yaml();
        let metadata = crate::parsing::workspace::parse_workspace_yaml(&workspace)?;
        let mut args = vec!["--resume".to_owned(), session.id.to_string()];
        if live_attach {
            args.push("--ui-server".to_owned());
        }
        Ok(Some(ResumeLaunch {
            args,
            cwd: metadata.cwd.map(PathBuf::from),
            label: "Copilot",
        }))
    }

    fn resolve(&self, id: &SessionId) -> Result<Option<SessionLocator>> {
        match resolve_session_path_direct(id.as_str(), &self.session_state_dir) {
            Ok(dir) => Ok(Some(Self::locator(id.clone(), dir))),
            Err(TracePilotError::SessionNotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod discovery_tests;
#[cfg(test)]
mod tests;
