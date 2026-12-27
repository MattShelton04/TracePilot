use super::super::{shared, turns};
use super::*;

#[test]
fn copilot_summary_is_derived_and_cached_until_fingerprint_changes() {
    let (_dir, session_path) = temp_session(&[
        ("session.start", serde_json::json!({ "cwd": "/repo" })),
        ("user.message", serde_json::json!({ "content": "hello" })),
    ]);
    let cache = event_cache(2);
    let session = copilot_session(&session_path, "session-a");
    let summary = load_cached_summary(&cache, &session).unwrap();
    let expected = session
        .provider
        .summary_from_events(
            &session.locator,
            &load_cached_typed_events(&cache, &session).unwrap().0,
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&summary).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );
    {
        let mut lru = cache.lock().unwrap();
        let entry = lru.get_mut("session-a").unwrap();
        let cached = entry
            .summary
            .as_deref()
            .expect("Copilot summary should be lazily cached");
        let mut sentinel = cached.clone();
        sentinel.summary = Some("Served from cache".into());
        entry.summary = Some(Arc::new(sentinel));
    }
    let second = load_cached_summary(&cache, &session).unwrap();
    assert_eq!(second.summary.as_deref(), Some("Served from cache"));
    let plan = session_path.join("plan.md");
    std::fs::write(&plan, "plan").unwrap();
    assert!(load_cached_summary(&cache, &session).unwrap().has_plan);
    std::fs::remove_file(&plan).unwrap();
    assert!(!load_cached_summary(&cache, &session).unwrap().has_plan);
}

#[test]
fn turn_cache_reuses_ipc_prepared_arc_without_cloning() {
    let (_dir, session_path) = temp_session(&[
        ("session.start", serde_json::json!({ "cwd": "/repo" })),
        ("user.message", serde_json::json!({ "content": "hello" })),
        (
            "assistant.message",
            serde_json::json!({ "content": "world" }),
        ),
    ]);
    let events = event_cache(2);
    let turns = Arc::new(std::sync::Mutex::new(crate::cache::build_session_lru(2)));
    let session = copilot_session(&session_path, "session-turns");

    let (first, _) = turns::load_cached_turns(&session, &turns, &events).unwrap();
    let (second, _) = turns::load_cached_turns(&session, &turns, &events).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.len(), 1);
}

#[test]
fn raw_inspector_promotes_once_and_preserves_cached_summary() {
    let (_dir, path) = temp_session(&[(
        "user.message",
        serde_json::json!({"content":"question", "extra": 42}),
    )]);
    let cache = event_cache(1);
    let session = copilot_session(&path, "inspector");
    let compact = load_cached_typed_events(&cache, &session).unwrap().0;
    assert!(compact[0].raw.data.is_null());
    load_cached_summary(&cache, &session).unwrap();
    let raw = shared::load_cached_raw_events(&cache, &session).unwrap();
    assert_eq!(raw[0].raw.data["extra"], 42);
    let next = shared::load_cached_raw_events(&cache, &session).unwrap();
    assert!(Arc::ptr_eq(&raw, &next));
    assert!(
        cache
            .lock()
            .unwrap()
            .peek("inspector")
            .unwrap()
            .summary
            .is_some()
    );
}
