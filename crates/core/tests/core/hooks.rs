use crate::{text, Folders};
use overseer_core::integration::{parse_status, render_status, run_hook, run_status_line};
use overseer_core::permissions::{self, answer, build_output, heartbeat, pending, rule_texts, Answer};
use serde_json::{json, Value};
use std::time::Duration;

#[test]
fn hook_writes_one_small_line() {
    let f = Folders::new();
    let long = "é".repeat(1000);
    let input = json!({ "session_id": "s1", "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": long }, "tool_response": "big" });
    run_hook(input.to_string().as_bytes());
    let written = text(f.overseer().join("events/s1.jsonl"));
    assert_eq!(written.lines().count(), 1);
    let o: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(o["tool_name"], "Bash");
    assert_eq!(o["tool_input"]["command"].as_str().unwrap().chars().count(), 400);
    assert!(o["tool_response"].is_null());
    assert!(o["_overseer_time"].is_string());

    run_hook("not json".as_bytes()); // never fails
    run_hook(r#"{"session_id":"../evil"}"#.as_bytes()); // never leaves the folder
    assert_eq!(std::fs::read_dir(f.overseer().join("events")).unwrap().count(), 1);
    assert!(!f.overseer().join("evil.jsonl").exists());
}

#[test]
fn big_event_files_keep_their_newer_half() {
    let f = Folders::new();
    let file = f.overseer().join("events/s1.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let old: String = (0..30_000).map(|i| format!("{{\"n\":{i},\"x\":\"{}\"}}\n", "y".repeat(60))).collect();
    std::fs::write(&file, old).unwrap();
    run_hook(r#"{"session_id":"s1","hook_event_name":"Stop"}"#.as_bytes());
    let now = text(&file);
    assert!(now.len() < 1_300_000);
    assert!(now.lines().all(|l| serde_json::from_str::<Value>(l).is_ok()));
    assert!(now.lines().last().unwrap().contains("Stop"));
}

const STATUS: &str = r#"{"session_id":"s1","model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},"cost":{"total_cost_usd":1.234},
 "context_window":{"used_percentage":42.4,"context_window_size":1000000},
 "rate_limits":{"five_hour":{"used_percentage":63,"resets_at":1795600000},"seven_day":{"used_percentage":12.5,"resets_at":1796000000}}}"#;

#[test]
fn status_line_parses_limits_and_renders() {
    let s = parse_status(STATUS.as_bytes()).unwrap();
    assert_eq!(s.context_used_percent, Some(42.4));
    assert_eq!(s.context_window_size, Some(1_000_000));
    assert_eq!(s.five_hour_used_percent, Some(63.0));
    assert_eq!(s.five_hour_resets_at, Some(1_795_600_000_000));
    assert_eq!(render_status(&s), "Opus 5.5 · ctx 42% · 5h 63% · 7d 13% · $1.23");
}

#[test]
fn status_line_saves_what_it_was_given() {
    let f = Folders::new();
    let mut out = vec![];
    run_status_line(STATUS.as_bytes(), &mut out);
    assert!(String::from_utf8(out).unwrap().starts_with("Opus 5.5 · ctx 42%"));
    assert_eq!(text(f.overseer().join("statusline/s1.json")), STATUS);
}

// ---------- permission prompts ----------

fn request() -> Value {
    json!({
        "session_id": "s1", "cwd": "C:/code/web", "hook_event_name": "PermissionRequest", "tool_name": "Bash",
        "tool_input": { "command": "npm test -- --watch=false", "description": "Run the tests" },
        "permission_suggestions": [{
            "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }], "behavior": "allow", "destination": "localSettings"
        }],
    })
}

fn ask(wait: u64) -> String {
    let mut out = vec![];
    permissions::run_hook(request().to_string().as_bytes(), &mut out, Duration::from_millis(wait), Duration::from_millis(10));
    String::from_utf8(out).unwrap()
}

#[test]
fn permission_hook_does_nothing_when_the_app_is_closed() {
    let _f = Folders::new();
    assert_eq!(ask(5000), "");
    assert!(pending().is_empty());
}

#[test]
fn permission_hook_waits_for_an_answer() {
    let _f = Folders::new();
    heartbeat();
    let hook = std::thread::spawn(|| ask(10_000));
    let p = (0..500)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            pending().into_iter().next()
        })
        .expect("a pending request");
    assert_eq!(p.session_id, "s1");
    assert_eq!(p.detail, "npm test -- --watch=false");
    assert_eq!(p.reason.as_deref(), Some("Run the tests"));
    assert_eq!(p.rules, ["Bash(npm test:*)"]);

    assert!(answer(&p.id, &Answer::Deny(Some("run only the settings tests".into()))).ok);
    let o: Value = serde_json::from_str(&hook.join().unwrap()).unwrap();
    let o = &o["hookSpecificOutput"];
    assert_eq!(o["hookEventName"], "PermissionRequest");
    assert_eq!(o["decision"], json!({ "behavior": "deny", "message": "run only the settings tests" }));
    assert!(pending().is_empty());
    assert!(!answer(&p.id, &Answer::AllowOnce).ok); // already answered
    assert!(!answer("../x", &Answer::AllowOnce).ok);
}

#[test]
fn permission_hook_times_out_quietly() {
    let _f = Folders::new();
    heartbeat();
    assert_eq!(ask(100), "");
    assert!(pending().is_empty());
}

#[test]
fn always_allow_uses_the_suggestion_with_the_chosen_place() {
    let input = request().as_object().unwrap().clone();
    let d = build_output(&input, &Answer::AllowAlways("userSettings".into()))["hookSpecificOutput"]["decision"].clone();
    assert_eq!(d["behavior"], "allow");
    let u = &d["updatedPermissions"][0];
    assert_eq!((&u["type"], &u["destination"]), (&json!("addRules"), &json!("userSettings")));
    assert_eq!(u["rules"][0]["ruleContent"], "npm test:*");

    let once = build_output(&input, &Answer::AllowOnce);
    assert!(once["hookSpecificOutput"]["decision"]["updatedPermissions"].is_null());

    let no_suggestion = json!({ "tool_name": "WebFetch", "tool_input": { "url": "https://x" } });
    assert_eq!(rule_texts(no_suggestion.as_object().unwrap()), ["WebFetch"]);
}
