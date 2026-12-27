use std::cell::Cell;
use std::io::Write;

use super::load_event_snapshot;

const EVENT: &str = "{\"type\":\"user.message\",\"data\":{\"content\":\"hello\"}}\n";

#[test]
fn append_during_read_is_not_a_complete_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(&path, EVENT).unwrap();
    let checks = Cell::new(0);
    let result = load_event_snapshot(&path, &|| {
        checks.set(checks.get() + 1);
        if checks.get() == 3 {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            file.write_all(EVENT.as_bytes()).unwrap();
        }
        false
    });
    assert!(
        result.is_err(),
        "an append after the initial fingerprint must be retried"
    );
    assert_eq!(
        load_event_snapshot(&path, &|| false)
            .unwrap()
            .parsed
            .unwrap()
            .events
            .len(),
        2
    );
}

#[test]
fn cancellation_is_checked_inside_a_single_large_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        format!(
            "{{\"type\":\"user.message\",\"data\":{{\"content\":\"{}\"}}}}",
            "x".repeat(2 * 1024 * 1024)
        ),
    )
    .unwrap();
    let checks = Cell::new(0);
    let result = load_event_snapshot(&path, &|| {
        checks.set(checks.get() + 1);
        checks.get() == 4
    });
    assert!(result.is_err());
    assert_eq!(
        checks.get(),
        4,
        "cancellation stops reading before the whole record is buffered"
    );
}

#[test]
fn unreadable_sources_are_not_missing_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    assert!(
        load_event_snapshot(&path, &|| false)
            .unwrap()
            .parsed
            .is_none()
    );
    // Nothing to recover: fail, so the index keeps its last good rows.
    for bytes in [&b"{broken"[..], &[0xff, 0xfe]] {
        std::fs::write(&path, bytes).unwrap();
        assert!(load_event_snapshot(&path, &|| false).is_err());
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(load_event_snapshot(&path, &|| false).is_err());
}

/// A CLI killed mid-append leaves a cut line, which a resumed CLI follows
/// with more lines. The snapshot keeps every other event and counts the
/// skipped lines, whether the cut ends in a partial character or not.
#[test]
fn cut_lines_are_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let cut_in_char = "{\"type\":\"user.message\",\"data\":{\"content\":\"✅".as_bytes();
    let cut_in_char = &cut_in_char[..cut_in_char.len() - 2];
    for cut in [&b"{\"type\":\"user.mess"[..], cut_in_char] {
        let mut bytes = EVENT.as_bytes().to_vec();
        bytes.extend_from_slice(cut);
        std::fs::write(&path, &bytes).unwrap();
        let tail = load_event_snapshot(&path, &|| false).unwrap();
        let parsed = tail.parsed.unwrap();
        assert_eq!(
            (parsed.events.len(), parsed.diagnostics.malformed_lines),
            (1, 1)
        );
        assert_eq!(
            tail.fingerprint.unwrap().size,
            bytes.len() as u64,
            "the fingerprint covers the cut bytes, so finishing them changes it"
        );

        bytes.extend_from_slice(b"\n");
        bytes.extend_from_slice(EVENT.as_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let parsed = load_event_snapshot(&path, &|| false)
            .unwrap()
            .parsed
            .unwrap();
        assert_eq!(
            (parsed.events.len(), parsed.diagnostics.malformed_lines),
            (2, 1)
        );
    }
}

#[test]
fn fractional_nano_aiu_and_lone_surrogates_do_not_block_indexing() {
    // Both shapes come from real Copilot CLI logs (1.0.86 shutdown metrics,
    // shell output truncated inside an emoji) and previously made the whole
    // snapshot "incomplete", so the session was never indexed again.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        concat!(
            r#"{"type":"tool.execution_complete","data":{"toolCallId":"t1","result":{"content":"<span>\ud83d\n"}}}"#,
            "\n",
            r#"{"type":"session.shutdown","data":{"totalNanoAiu":528375599.99999994,"modelMetrics":{"gpt-5.6-luna":{"totalNanoAiu":528375599.99999994}}}}"#,
            "\n",
        ),
    )
    .unwrap();

    let parsed = load_event_snapshot(&path, &|| false)
        .unwrap()
        .parsed
        .unwrap();
    assert_eq!(parsed.events.len(), 2);
    let super::TypedEventData::SessionShutdown(shutdown) = &parsed.events[1].typed_data else {
        panic!("shutdown should decode as typed data");
    };
    assert_eq!(shutdown.total_nano_aiu, Some(528_375_600));
    assert_eq!(
        shutdown.model_metrics.as_ref().unwrap()["gpt-5.6-luna"].total_nano_aiu,
        Some(528_375_600)
    );
}

#[test]
fn compact_single_pass_matches_full_parse_on_turns_incidents_prs_and_edge_cases() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let lines = [
        // Standard ordered keys
        r#"{"type":"session.start","id":"e1","timestamp":"2026-04-01T10:00:00Z","data":{"sessionId":"s1","selectedModel":"claude-sonnet-4.5"}}"#,
        r#"{"type":"user.message","id":"e2","timestamp":"2026-04-01T10:00:01Z","data":{"content":"Open a PR"}}"#,
        r#"{"type":"assistant.turn_start","id":"e3","timestamp":"2026-04-01T10:00:02Z","data":{"turnId":"1"}}"#,
        // Out-of-order keys (`data` before `type`)
        r#"{"data":{"toolCallId":"tc1","toolName":"bash","arguments":{"command":"gh pr create --fill"}},"id":"e4","timestamp":"2026-04-01T10:00:03Z","type":"tool.execution_start"}"#,
        r#"{"type":"tool.execution_complete","id":"e5","timestamp":"2026-04-01T10:00:04Z","data":{"toolCallId":"tc1","success":true,"shellExecution":{"exitCode":0},"result":{"content":"https://github.com/MattShelton04/TracePilot/pull/42"}}}"#,
        // Incident event must retain raw.data verbatim for session_incidents.detail_json
        r#"{"type":"session.error","id":"e6","timestamp":"2026-04-01T10:00:05Z","data":{"errorType":"rate_limit","message":"slow down","statusCode":429}}"#,
        // Unknown event type retains raw.data and emits the same warning
        r#"{"type":"future.custom_event","id":"e7","timestamp":"2026-04-01T10:00:06Z","data":{"hello":"world"}}"#,
        // Schema mismatch on out-of-order keys falls back to TypedEventData::Other with original payload
        r#"{"data":{"turnId":12345},"id":"e8","type":"assistant.turn_end"}"#,
        r#"{"type":"assistant.turn_end","id":"e9","timestamp":"2026-04-01T10:00:07Z","data":{"turnId":"1"}}"#,
    ];
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();

    let full = super::parse_typed_events(&path).unwrap();
    let compact = super::parse_typed_events_compact(&path).unwrap();

    assert_eq!(full.events.len(), compact.events.len());
    assert_eq!(
        full.diagnostics.total_events,
        compact.diagnostics.total_events
    );
    assert_eq!(
        full.diagnostics.typed_events,
        compact.diagnostics.typed_events
    );
    assert_eq!(
        full.diagnostics.fallback_events,
        compact.diagnostics.fallback_events
    );
    assert_eq!(
        full.diagnostics.malformed_lines,
        compact.diagnostics.malformed_lines
    );

    // Known non-incident events drop raw.data; incident & unknown events retain it.
    assert!(compact.events[1].raw.data.is_null());
    assert!(compact.events[3].raw.data.is_null());
    assert_eq!(compact.events[5].raw.data, full.events[5].raw.data);
    assert_eq!(compact.events[6].raw.data, full.events[6].raw.data);
    assert_eq!(compact.events[7].raw.data, full.events[7].raw.data);

    // Reconstructed turns and extracted PRs match byte-for-byte.
    let full_turns = crate::turns::reconstruct_turns(&full.events);
    let compact_turns = crate::turns::reconstruct_turns(&compact.events);
    assert_eq!(
        serde_json::to_value(&full_turns).unwrap(),
        serde_json::to_value(&compact_turns).unwrap()
    );

    let hint = crate::pull_requests::RepositoryHint::default();
    let full_prs = crate::pull_requests::extract_pull_requests(&full.events, hint);
    let compact_prs = crate::pull_requests::extract_pull_requests(&compact.events, hint);
    assert_eq!(full_prs, compact_prs);
    assert_eq!(compact_prs.pull_requests.len(), 1);
    assert_eq!(compact_prs.pull_requests[0].key.number, 42);
}

#[test]
fn compact_keeps_legacy_enterprise_links_and_rejects_untrusted_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let lines = [
        r#"{"type":"user.message","data":{"content":"x"},"type":"assistant.message"}"#,
        r#"{"type":"user.message","id":null,"id":"id","data":{}}"#,
        r#"{"type":"session.context_changed","data":{"context":{"repository":"team/lantern","repositoryHost":"code.example.com"}}}"#,
        r#"{"type":"user.message","data":{"source":{"kind":"system"},"content":"https://github.com/team/lantern/pull/99"}}"#,
        r#"{"type":"tool.execution_start","data":{"turnId":1,"toolCallId":"t","toolName":"bash","arguments":{"command":"gh pr create --fill"}}}"#,
        r#"{"type":"tool.execution_complete","data":{"turnId":1,"toolCallId":"t","success":true,"result":{"content":"https://code.example.com/team/lantern/pull/42"}}}"#,
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();
    for parsed in [
        super::parse_typed_events(&path).unwrap(),
        super::parse_typed_events_compact(&path).unwrap(),
    ] {
        assert_eq!(parsed.diagnostics.malformed_lines, 2);
        assert_eq!(parsed.events.len(), 4);
        let prs = crate::pull_requests::extract_pull_requests(&parsed.events, Default::default());
        assert_eq!(prs.pull_requests.len(), 1);
        assert_eq!(prs.pull_requests[0].key.number, 42);
        assert_eq!(prs.pull_requests[0].key.host, "code.example.com");
    }
}
