use crate::fixture;
use overseer_core::conversation::{self, Role};
use overseer_core::models::{EventKind, Session, StatusSnapshot};
use overseer_core::transcript::apply_line;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn parse() -> Session {
    let mut s = Session::new(&fixture(), None);
    for line in crate::text(fixture()).lines() {
        apply_line(&mut s, line.as_bytes());
    }
    s
}

#[test]
fn reads_metadata() {
    let s = parse();
    assert_eq!(s.cwd.as_deref(), Some("/home/dev/project"));
    assert_eq!(s.version.as_deref(), Some("2.1.330"));
    assert_eq!(s.entrypoint.as_deref(), Some("cli"));
    assert_eq!(s.model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(s.model_name.as_deref(), Some("Opus 5.5"));
    assert_eq!(*s.skill_list, ["pdf", "docs", "my-plugin:deploy"]);
}

#[test]
fn counts_usage_once_per_message_and_keeps_the_final_output_count() {
    let s = parse();
    assert_eq!(s.calls, 2);
    assert_eq!(s.input, 30); // 10 + 20, the repeated msg_1 chunk is not double counted
    assert_eq!(s.output, 100); // msg_1 grows from 5 to 40, plus 60
    assert_eq!((s.cache_read, s.cache_write), (2500, 200));
    assert_eq!(s.last_context, 1520);
    assert_eq!(s.usages.len(), 2);
    assert_eq!(s.usages[0].output, 40);
}

#[test]
fn records_tools_mcp_skills_files_and_errors() {
    let s = parse();
    assert_eq!(s.tool_calls, 4);
    assert_eq!(s.tools["Bash"], 1);
    assert_eq!(s.mcp["github"], 1);
    assert_eq!(s.skills["pdf"], 1);
    assert_eq!(s.files_changed["/home/dev/project/src/app.ts"], 1);
    assert_eq!(s.errors, 1);
    let tool = |name: &str| s.events.iter().find(|e| e.kind == EventKind::Tool && *e.name == *name);
    assert_eq!(&*tool("Bash").unwrap().detail, "Run the tests");
    assert!(tool("github · create_issue").is_some());
}

#[test]
fn ignores_system_wrappers_and_meta_messages() {
    let s = parse();
    assert_eq!(s.prompts, 1);
    assert_eq!(s.first_prompt.as_deref(), Some("Please fix the failing test in src/app.ts"));
    assert!(!s.events.iter().any(|e| e.detail.contains("compact")));
}

#[test]
fn infers_the_context_window() {
    let mut s = Session { model: Some("claude-sonnet-4-6".into()), last_context: 150_000, ..Default::default() };
    assert_eq!(s.context_window(), 200_000);
    s.last_context = 250_000;
    assert_eq!(s.context_window(), 1_000_000);
    s.status = Some(StatusSnapshot { context_window_size: Some(400_000), ..Default::default() });
    assert_eq!(s.context_window(), 400_000);
    assert!(s.exact_context_window().is_some());
}

#[test]
fn odd_records_are_skipped_without_losing_the_rest() {
    let mut s = Session::default();
    for line in [
        r#"{"type":"assistant","timestamp":12,"cwd":["x"],"message":"not an object"}"#,
        r#"{"type":"assistant","message":{"id":"m","model":null,"usage":null,"content":[1,null,{"type":"tool_use","name":"Bash","input":"text"}]}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":[{"type":"text","text":"boom"}]}]}}"#,
        r#"{"type":"user","message":{"content":{"a":1}}}"#,
        r#"{"type":"assistant","message":{"id":"m2","usage":{"input_tokens":"7","output_tokens":3}}"#, // cut off
        r#"{"type":"assistant","message":{"id":"m2","usage":{"input_tokens":"7","output_tokens":3,"new_field":{"x":[]}}}}"#,
    ] {
        apply_line(&mut s, line.as_bytes());
    }
    assert_eq!((s.tool_calls, s.errors, s.input, s.output), (1, 1, 7, 3));
    assert_eq!(&*s.events[1].detail, "boom");
}

fn search(query: &str) -> Vec<conversation::Hit> {
    let s = Arc::new(Session::new(&fixture(), None));
    conversation::search(&[s], query, 10, &AtomicBool::new(false))
}

#[test]
fn search_finds_prompts_replies_and_tool_calls() {
    assert!(search("FAILING test").iter().any(|h| h.role == Role::You && h.snippet.contains("failing test")));
    assert!(search("Run the tests").iter().any(|h| h.role == Role::Tool));
    assert!(search("nothing-like-this").is_empty());
}

#[test]
fn conversation_skips_system_wrappers() {
    let items = conversation::read(&fixture(), 400);
    assert_eq!(items[0].role, Role::You);
    assert!(!items.iter().any(|i| i.text.contains("system-reminder") || i.text.contains("command-name")));
    assert!(items.iter().any(|i| i.role == Role::Tool && i.tool.as_deref() == Some("github · create_issue")));
    assert_eq!(conversation::read(&fixture(), 2).len(), 2);
}
