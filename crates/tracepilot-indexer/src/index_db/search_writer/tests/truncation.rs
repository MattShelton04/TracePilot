use tracepilot_core::utils::truncate_utf8;

#[test]
fn test_truncate_utf8_short() {
    assert_eq!(truncate_utf8("hello", 10), "hello");
}

#[test]
fn test_truncate_utf8_exact() {
    assert_eq!(truncate_utf8("hello", 5), "hello");
}

#[test]
fn test_truncate_utf8_cuts() {
    assert_eq!(truncate_utf8("hello world", 5), "hello");
}

#[test]
fn test_truncate_utf8_unicode() {
    // Multi-byte chars should not be split mid-character
    let text = "héllo wörld";
    let result = truncate_utf8(text, 6);
    assert!(result.len() <= 6);
    assert!(result.is_char_boundary(result.len()));
}

#[test]
fn result_prefix_matches_truncation_after_combining_fields() {
    use super::super::tool_extraction::extract_tool_result;
    let detail = "🦀".repeat(1_000);
    for length in [0, 1, 394, 395, 398, 399, 400, 401, 10_000] {
        let content = "x".repeat(length);
        let combined = if content.is_empty() {
            detail.clone()
        } else {
            format!("{content}\n{detail}")
        };
        let result = serde_json::json!({"content": content, "detailedContent": detail});
        assert_eq!(
            extract_tool_result("generic", &result),
            truncate_utf8(&combined, 400)
        );
    }
    let extended = serde_json::json!({"content":"abc", "detailedContent":"abcdef"});
    assert_eq!(extract_tool_result("shell", &extended), "abcdef");
    let repeated = serde_json::json!({"content":"abcdef", "detailedContent":" bcd "});
    assert_eq!(extract_tool_result("shell", &repeated), "abcdef");
}
