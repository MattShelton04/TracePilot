//! Session titles and the durations of sessions without a `cost-state`.

use tracepilot_test_support::claude::{OPUS, Transcript, Usage, text, write_session};
use tracepilot_test_support::claude_scenarios as fixtures;

use super::super::summary::summarize;
use super::parse;
use crate::ids::SessionId;

fn summary_of(t: &Transcript) -> crate::models::session_summary::SessionSummary {
    let files = write_session(t, &[]);
    summarize(&SessionId::from_validated("s"), &parse(&files)).0
}

/// Like a Copilot session nobody typed into: no turns, so "hide empty"
/// hides it, and no title, so it reads as untitled rather than `/model`.
/// The conversation still shows the commands.
#[test]
fn a_session_of_slash_commands_only_is_empty_and_untitled() {
    let parsed = parse(&fixtures::commands_only());
    let (summary, turns, metrics) = summarize(&SessionId::from_validated("s"), &parsed);
    assert_eq!(summary.turn_count, Some(0), "no prompt and no model call");
    assert_eq!(summary.summary, None);
    assert!(metrics.is_none(), "no model call, no metrics");
    assert!(!turns.is_empty(), "the commands still render");
}

#[test]
fn a_renamed_session_of_slash_commands_keeps_its_name() {
    let mut t = Transcript::main();
    t.user(serde_json::json!({"message": {"role": "user",
        "content": "<command-name>/model</command-name>\n<command-args>opus</command-args>"}}));
    t.bookkeeping(serde_json::json!({"type": "custom-title", "customTitle": "Scratch"}));
    let summary = summary_of(&t);
    assert_eq!(summary.summary.as_deref(), Some("Scratch"));
    assert_eq!(summary.turn_count, Some(0));
}

#[test]
fn a_prompt_without_a_model_call_is_not_empty() {
    let mut t = Transcript::main();
    t.prompt("Add retries.");
    assert_eq!(summary_of(&t).turn_count, Some(1));
}

#[test]
fn a_typed_prompt_names_the_session_before_any_command() {
    let mut t = Transcript::main();
    t.user(serde_json::json!({"message": {"role": "user",
        "content": "<command-name>/model</command-name>\n<command-args>opus</command-args>"}}));
    t.prompt("Add retries.");
    assert_eq!(summary_of(&t).summary.as_deref(), Some("Add retries."));
}

#[test]
fn a_pasted_prompt_title_has_no_paste_tags() {
    let mut t = Transcript::main();
    t.prompt("<pasted_content id=\"7\">\nAdd retries to the uploader.\n</pasted_content id=\"7\">");
    assert_eq!(
        summary_of(&t).summary.as_deref(),
        Some("Add retries to the uploader.")
    );
}

/// The clock ticks one second per record. A call's API time runs from the
/// record before it to its last record.
#[test]
fn durations_without_a_snapshot_come_from_transcript_timestamps() {
    let u = Usage::new(1, 0, 0, 1);
    let mut t = Transcript::main();
    t.prompt("First."); // 1 s
    t.call("m1", OPUS, vec![text("a"), text("b")], u, "end_turn"); // 2 s, 3 s
    t.idle(60);
    t.prompt("Second."); // 64 s
    t.call("m2", OPUS, vec![text("c")], u, "end_turn"); // 65 s
    // A call whose clock goes backwards is left out, not counted as negative.
    t.prompt("Third."); // 66 s
    t.at(10).call("m3", OPUS, vec![text("d")], u, "end_turn");
    let metrics = summary_of(&t).shutdown_metrics.expect("recorded calls");
    assert_eq!(metrics.total_api_duration_ms, Some(2_000 + 1_000));
    assert_eq!(metrics.total_duration_ms, Some(65_000));
    assert_eq!(metrics.coverage.as_ref().unwrap().snapshot_line, None);
}

#[test]
fn durations_with_a_snapshot_stay_as_reported() {
    let files = fixtures::resumed(false);
    let parsed = parse(&files);
    let snapshot = parsed.cost_snapshots.last().expect("snapshot").clone();
    let (_, _, metrics) = summarize(&SessionId::from_validated("s"), &parsed);
    let metrics = metrics.expect("metrics");
    assert_eq!(
        metrics.total_api_duration_ms,
        snapshot.total_api_duration_ms
    );
    assert_eq!(metrics.total_duration_ms, snapshot.total_duration_ms);
}

/// A run, a `/rename` (when `renamed`), then a resumed run (appended to the
/// same file) whose `ai-title` comes after the rename.
fn resumed_session(renamed: bool) -> Transcript {
    let u = Usage::new(1, 0, 0, 1);
    let mut t = Transcript::main();
    t.prompt("Add retries.");
    t.call("m1", OPUS, vec![text("Added.")], u, "end_turn");
    t.bookkeeping(serde_json::json!({"type": "ai-title", "aiTitle": "Add upload retries"}));
    for _ in 0..u8::from(renamed) * 2 {
        t.bookkeeping(serde_json::json!({"type": "custom-title", "customTitle": "Uploader work"}));
    }
    t.cost_state(&[(OPUS, u, 0.01)]);
    t.idle(3600);
    t.prompt("Now the downloader.");
    t.call("m2", OPUS, vec![text("Done.")], u, "end_turn");
    t.bookkeeping(serde_json::json!({"type": "ai-title", "aiTitle": "Add download retries"}));
    t
}

#[test]
fn a_custom_title_overrides_a_later_ai_title() {
    let t = resumed_session(true);
    assert_eq!(summary_of(&t).summary.as_deref(), Some("Uploader work"));
}

#[test]
fn without_a_custom_title_the_latest_ai_title_names_the_session() {
    let t = resumed_session(false);
    assert_eq!(
        summary_of(&t).summary.as_deref(),
        Some("Add download retries")
    );
}

#[test]
fn the_latest_custom_title_wins_and_a_blank_one_is_ignored() {
    let mut t = resumed_session(true);
    t.bookkeeping(serde_json::json!({"type": "custom-title", "customTitle": "Retry work"}));
    t.bookkeeping(serde_json::json!({"type": "custom-title", "customTitle": "  "}));
    assert_eq!(summary_of(&t).summary.as_deref(), Some("Retry work"));
}

#[test]
fn a_custom_title_is_bookkeeping_not_a_user_turn() {
    let files = write_session(&resumed_session(true), &[]);
    let parsed = parse(&files);
    assert!(parsed.diagnostics.unknown_record_types.is_empty());
    let (_, turns, _) = summarize(&SessionId::from_validated("s"), &parsed);
    let prompts: Vec<_> = super::user_turns(&turns)
        .iter()
        .filter_map(|turn| turn.user_message.as_deref())
        .collect();
    assert_eq!(prompts, ["Add retries.", "Now the downloader."]);
}

#[test]
fn compact_parse_matches_full_parse_summary_turns_and_metrics() {
    use crate::provider::SessionProvider;
    use crate::provider::claude_code::ClaudeCodeProvider;
    use tracepilot_test_support::{claude_metrics, claude_scenarios};

    for files in [
        claude_metrics::snapshot_and_tail(true),
        claude_metrics::rewound_edit(),
        claude_metrics::resumed_across_days(true),
        claude_scenarios::compaction_cycle(),
        claude_scenarios::tool_hazards(),
    ] {
        let provider = ClaudeCodeProvider::new(files.root.path());
        let locator = provider.discover(&|| false).unwrap().remove(0);
        let strict = provider.load_snapshot(&locator, true, &|| false).unwrap();
        let display = provider.load_snapshot(&locator, false, &|| false).unwrap();
        assert_eq!(
            serde_json::to_value(&strict.summary).unwrap(),
            serde_json::to_value(&display.summary).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&strict.turns).unwrap(),
            serde_json::to_value(&display.turns).unwrap()
        );
        assert_eq!(strict.metrics.is_some(), display.metrics.is_some());
        if let (Some(a), Some(b)) = (strict.metrics, display.metrics) {
            assert_eq!(a.segments.len(), b.segments.len());
            for (sa, sb) in a.segments.iter().zip(&b.segments) {
                assert_eq!(
                    (
                        sa.start,
                        sa.end,
                        sa.requests,
                        sa.api_duration_ms,
                        sa.partial
                    ),
                    (
                        sb.start,
                        sb.end,
                        sb.requests,
                        sb.api_duration_ms,
                        sb.partial
                    )
                );
                assert_eq!(
                    serde_json::to_value(&sa.model_metrics).unwrap(),
                    serde_json::to_value(&sb.model_metrics).unwrap()
                );
            }
            assert_eq!(
                serde_json::to_value(crate::models::session_summary::ShutdownMetrics::from(a))
                    .unwrap(),
                serde_json::to_value(crate::models::session_summary::ShutdownMetrics::from(b))
                    .unwrap()
            );
        }
        assert!(
            strict
                .events
                .unwrap()
                .iter()
                .all(|e| e.raw.native.is_none()),
            "strict indexing parse should drop raw native records"
        );
    }
}
